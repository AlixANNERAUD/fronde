//! The nodes connected now (ADR 0023). A node opens a WebSocket to `GET /node/ws`; the binary
//! messages of that WebSocket carry one HTTP/2 connection, on which the side that accepts the
//! link is the client. [`Registry`] keeps the client side of each connected node.

use async_trait::async_trait;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use fronde_protocol::node::{NODE_PROTOCOL, NODE_PROTOCOL_HEADER};
use futures::{SinkExt as _, StreamExt as _, future::ready};
use hyper::client::conn::http2::{self, SendRequest};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Mutex, broadcast};
use tokio::task::AbortHandle;
use tokio_util::io::{CopyToBytes, SinkWriter, StreamReader};

/// How often each side pings the other, and how long it waits for the answer before it closes
/// the connection.
const PING: Duration = Duration::from_secs(20);

/// How long a relay waits before it checks a removal again, after a check that could not tell.
const RECHECK: Duration = Duration::from_secs(20);

/// An optional promise on one connection and on the page itself. Protocol 1 alone does not
/// say how a paired interface handles a request for a new conversation in simple mode.
pub const NEW_CONVERSATION_HEADER: &str = "fronde-peer-new";

pub fn offers_new_conversation(headers: &HeaderMap) -> bool {
    let mut values = headers.get_all(NEW_CONVERSATION_HEADER).iter();
    matches!((values.next(), values.next()), (Some(value), None) if value == "1")
}

/// A paired node, as the registry knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub token_digest: String,
}

/// The paired nodes, as their owner of this crate stores them.
#[async_trait]
pub trait Store: Send + Sync + 'static {
    /// The node whose token has this digest.
    async fn by_digest(&self, token_digest: &str) -> anyhow::Result<Option<Node>>;

    /// Records that the node of this token is connected. False when the token is no longer
    /// valid.
    async fn seen(&self, token_digest: &str) -> anyhow::Result<bool>;
}

/// A node connected now.
#[derive(Clone)]
pub struct Connection {
    pub sender: SendRequest<Body>,
    pub can_start: bool,
    /// The address that the node used: the `Host` of its connection.
    pub route: Option<String>,
}

/// The nodes connected now, by identifier.
pub struct Registry {
    store: Arc<dyn Store>,
    /// What the refusals call the side that accepts: `central` or `accepting node`.
    acceptor: &'static str,
    connected: Mutex<HashMap<String, Link>>,
    /// Tells a connection from the one that replaced it.
    next: AtomicU64,
    /// The identifiers of the nodes whose token was removed or replaced. Aborting the
    /// connection task does not end a relayed browser socket, so the relay tasks listen here,
    /// check their token and close their sockets themselves.
    revoked: broadcast::Sender<String>,
}

struct Link {
    connection: Connection,
    token_digest: String,
    generation: u64,
    /// The task that drives the connection: aborting it closes the connection.
    task: AbortHandle,
}

impl Registry {
    pub fn new(store: Arc<dyn Store>, acceptor: &'static str) -> Self {
        Self {
            store,
            acceptor,
            connected: Mutex::default(),
            next: AtomicU64::new(0),
            revoked: broadcast::channel(16).0,
        }
    }

    /// Receives the identifier of each node whose token was removed or replaced.
    pub fn revocations(&self) -> broadcast::Receiver<String> {
        self.revoked.subscribe()
    }

    /// The connection of the node, when it holds the node's current token.
    pub async fn connection(&self, node: &Node) -> Option<Connection> {
        self.connected
            .lock()
            .await
            .get(&node.id)
            .filter(|link| link.token_digest == node.token_digest)
            .map(|link| link.connection.clone())
    }

    /// Closes a connection whose token was replaced, and tells the relayed browser sockets of
    /// the node to check their token. The broadcast does not depend on a link: the link may have
    /// dropped while a relayed socket stayed open. Each relay compares its own token with the
    /// store, so a relay that started with the new token stays open.
    pub async fn disconnect_revoked(&self, id: &str) -> anyhow::Result<()> {
        let closed = self.close_revoked_link(id).await;
        let _ = self.revoked.send(id.to_owned());
        closed
    }

    async fn close_revoked_link(&self, id: &str) -> anyhow::Result<()> {
        let mut connected = self.connected.lock().await;
        // Check the link under the same lock used to install it, so a stale link cannot
        // register after this check closes a revoked connection.
        if let Some(link) = connected.get(id)
            && self.store.by_digest(&link.token_digest).await?.is_none()
        {
            link.task.abort();
            connected.remove(id);
        }
        Ok(())
    }

    /// Closes the connection of a node that was just removed, and tells the relayed browser
    /// sockets of that node to close. The broadcast does not depend on a link: the link may have
    /// dropped after a relay took its sender.
    pub async fn disconnect_removed(&self, id: &str) {
        if let Some(link) = self.connected.lock().await.remove(id) {
            link.task.abort();
        }
        let _ = self.revoked.send(id.to_owned());
    }

    /// Returns when the token of `node` is gone from the store. `events` must come from
    /// [`Registry::revocations`], subscribed before the node was read.
    pub async fn removal(&self, mut events: broadcast::Receiver<String>, node: &Node) {
        wait_for_removal(&mut events, &node.id, RECHECK, || {
            presence(self.store.as_ref(), &node.token_digest)
        })
        .await;
    }

    /// True when the store no longer holds the token of `node`. Then the relayed browser sockets
    /// of the node are told to close. Another process can remove the node, for example
    /// `fronde-central person remove`.
    async fn removed(&self, node: &Node) -> bool {
        if matches!(self.seen(node).await, Ok(false)) {
            let _ = self.revoked.send(node.id.clone());
            return true;
        }
        false
    }

    /// `GET /node/ws`: a node with a known token and this protocol version connects.
    pub async fn accept(
        self: Arc<Self>,
        headers: &HeaderMap,
        upgrade: WebSocketUpgrade,
    ) -> Response {
        let acceptor = self.acceptor;
        let version = headers
            .get(NODE_PROTOCOL_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u32>().ok());
        if version != Some(NODE_PROTOCOL) {
            let theirs = version.map_or_else(|| "none".to_owned(), |version| version.to_string());
            let refusal = format!(
                "this {acceptor} speaks node protocol {NODE_PROTOCOL} and the node speaks \
                 {theirs}; update the older of the two"
            );
            return (StatusCode::BAD_REQUEST, refusal).into_response();
        }
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let node = match token {
            Some(token) => self.store.by_digest(&crate::pairing::digest(token)).await,
            None => Ok(None),
        };
        let route = headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let can_start = offers_new_conversation(headers);
        match node {
            Ok(Some(node)) => upgrade.on_upgrade(move |socket| async move {
                self.serve(node, route, can_start, socket).await;
            }),
            Ok(None) => (
                StatusCode::UNAUTHORIZED,
                format!(
                    "the {acceptor} does not know this node token; it was removed or never \
                     paired: link the node again with `fronde link`"
                ),
            )
                .into_response(),
            Err(error) => {
                tracing::error!("cannot read the nodes: {error:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("the {acceptor} cannot check the token now; the node tries again"),
                )
                    .into_response()
            }
        }
    }

    /// Runs the HTTP/2 client of `node` on `socket` until the connection ends. A new connection
    /// of the same node replaces this one.
    async fn serve(&self, node: Node, route: Option<String>, can_start: bool, socket: WebSocket) {
        let handshake = http2::Builder::new(TokioExecutor::new())
            .timer(TokioTimer::new())
            .keep_alive_interval(PING)
            .keep_alive_timeout(PING)
            .keep_alive_while_idle(true)
            .handshake(TokioIo::new(byte_stream(socket)))
            .await;
        let (sender, connection) = match handshake {
            Ok(pair) => pair,
            Err(error) => {
                tracing::warn!(
                    "node {} ({}): no HTTP/2 connection: {error}",
                    node.name,
                    node.id
                );
                return;
            }
        };
        let generation = self.next.fetch_add(1, Ordering::Relaxed);
        let shown_route = route.clone().unwrap_or_else(|| "unknown".to_owned());
        let mut task = {
            let mut connected = self.connected.lock().await;
            // Keep the lock from the token check through registration. Revocation must
            // either be visible here or find this link after it registers. A database error
            // refuses the new link: the node retries, while links already open stay open.
            if !matches!(self.seen(&node).await, Ok(true)) {
                return;
            }
            let task = tokio::spawn(connection);
            let link = Link {
                connection: Connection {
                    sender,
                    route,
                    can_start,
                },
                token_digest: node.token_digest.clone(),
                generation,
                task: task.abort_handle(),
            };
            if let Some(earlier) = connected.insert(node.id.clone(), link) {
                earlier.task.abort();
            }
            task
        };
        tracing::info!(
            "node {} ({}) connected through {shown_route}",
            node.name,
            node.id
        );
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
        let ended = loop {
            tokio::select! {
                ended = &mut task => break ended,
                _ = interval.tick() => {
                    // The command line can remove a node from another process.
                    if self.removed(&node).await {
                        task.abort();
                        break task.await;
                    }
                }
            }
        };
        {
            let mut connected = self.connected.lock().await;
            if connected
                .get(&node.id)
                .is_some_and(|link| link.generation == generation)
            {
                connected.remove(&node.id);
            }
        }
        let _ = self.seen(&node).await;
        match ended {
            Ok(Ok(())) => tracing::info!("node {} ({}) disconnected", node.name, node.id),
            Ok(Err(error)) => {
                tracing::info!("node {} ({}) disconnected: {error}", node.name, node.id)
            }
            // Replaced by a newer connection, or removed.
            Err(_) => tracing::info!("node {} ({}) connection closed", node.name, node.id),
        }
    }

    async fn seen(&self, node: &Node) -> anyhow::Result<bool> {
        self.store
            .seen(&node.token_digest)
            .await
            .inspect_err(|error| {
                tracing::warn!("cannot record when node {} was seen: {error:#}", node.id);
            })
    }
}

/// Whether the store still holds a relay's token.
#[derive(Debug, PartialEq, Eq)]
pub enum Presence {
    Present,
    Gone,
    /// The store could not answer.
    Unknown,
}

/// Looks for the node that holds `token_digest`. A relay compares its own token with the store,
/// so a node that paired again closes only the relays that use the replaced token.
pub async fn presence(store: &dyn Store, token_digest: &str) -> Presence {
    match store.by_digest(token_digest).await {
        Ok(Some(_)) => Presence::Present,
        Ok(None) => Presence::Gone,
        Err(error) => {
            tracing::warn!("cannot check whether a relayed node still exists: {error:#}");
            Presence::Unknown
        }
    }
}

/// Returns when `events` closes or when `check` says that the node of this relay is gone. An
/// event for `id` and a lagged receiver both start a check: the event of a node that paired again
/// must not close a relay that uses the new token, and a missed removal must not be ignored,
/// because no other check would close the socket. When a check cannot tell, the wait repeats it
/// every `retry`, until a check succeeds.
async fn wait_for_removal<F, Fut>(
    events: &mut broadcast::Receiver<String>,
    id: &str,
    retry: Duration,
    check: F,
) where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Presence>,
{
    let mut retry_at: Option<tokio::time::Instant> = None;
    loop {
        let timer = async {
            match retry_at {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) if event != id => continue,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = timer => {}
        }
        match check().await {
            Presence::Gone => return,
            Presence::Present => retry_at = None,
            Presence::Unknown => retry_at = Some(tokio::time::Instant::now() + retry),
        }
    }
}

/// The binary messages of `socket` as one stream of bytes. A text message, a ping or a pong
/// carries no bytes; a close message ends the stream.
fn byte_stream(socket: WebSocket) -> impl AsyncRead + AsyncWrite + Send + Unpin + 'static {
    let (sink, stream) = socket.split();
    let reader = StreamReader::new(
        stream
            .take_while(|message| ready(!matches!(message, Ok(Message::Close(_)))))
            .filter_map(|message| {
                ready(match message {
                    Ok(Message::Binary(bytes)) => Some(Ok(bytes)),
                    Ok(_) => None,
                    Err(error) => Some(Err(io::Error::other(error))),
                })
            }),
    );
    let writer = SinkWriter::new(CopyToBytes::new(
        sink.sink_map_err(io::Error::other)
            .with(|bytes: Bytes| ready(Ok::<_, io::Error>(Message::Binary(bytes)))),
    ));
    tokio::io::join(reader, writer)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store that holds no node.
    struct Empty;

    #[async_trait]
    impl Store for Empty {
        async fn by_digest(&self, _: &str) -> anyhow::Result<Option<Node>> {
            Ok(None)
        }

        async fn seen(&self, _: &str) -> anyhow::Result<bool> {
            Ok(false)
        }
    }

    fn registry() -> Registry {
        Registry::new(Arc::new(Empty), "central")
    }

    #[tokio::test]
    async fn a_removal_is_broadcast_without_a_connected_link() {
        let registry = registry();
        let mut revocations = registry.revocations();
        registry.disconnect_removed("n1").await;
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }

    #[tokio::test]
    async fn a_node_removed_by_another_process_is_broadcast() {
        let registry = registry();
        let mut revocations = registry.revocations();
        let node = Node {
            id: "n1".into(),
            name: "n1".into(),
            token_digest: "n1".into(),
        };
        assert!(registry.removed(&node).await);
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }

    #[tokio::test]
    async fn a_replaced_token_is_broadcast_without_a_connected_link() {
        let registry = registry();
        let mut revocations = registry.revocations();
        registry.disconnect_revoked("n1").await.unwrap();
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }

    const NO_WAIT: Duration = Duration::from_millis(5);

    #[tokio::test]
    async fn a_lagged_receiver_checks_whether_its_node_still_exists() {
        let (sender, mut events) = broadcast::channel(1);
        // The removal of "n1" is overwritten before the receiver reads.
        sender.send("n1".into()).unwrap();
        sender.send("n2".into()).unwrap();
        wait_for_removal(&mut events, "n1", NO_WAIT, || async { Presence::Gone }).await;

        let (sender, mut events) = broadcast::channel(1);
        sender.send("n1".into()).unwrap();
        sender.send("n2".into()).unwrap();
        let wait = wait_for_removal(&mut events, "n1", NO_WAIT, || async { Presence::Present });
        tokio::pin!(wait);
        assert!(futures::poll!(&mut wait).is_pending());
    }

    #[tokio::test]
    async fn a_failed_check_is_repeated_until_it_succeeds() {
        let (sender, mut events) = broadcast::channel(1);
        sender.send("n1".into()).unwrap();
        sender.send("n2".into()).unwrap();
        let checks = std::sync::atomic::AtomicUsize::new(0);
        // The first two checks fail: nothing else would wake the wait afterwards.
        tokio::time::timeout(
            Duration::from_secs(5),
            wait_for_removal(&mut events, "n1", NO_WAIT, || async {
                match checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                    0 | 1 => Presence::Unknown,
                    _ => Presence::Gone,
                }
            }),
        )
        .await
        .unwrap();
        assert_eq!(checks.load(std::sync::atomic::Ordering::Relaxed), 3);
        drop(sender);
    }

    #[tokio::test]
    async fn an_event_for_a_replaced_token_keeps_a_relay_that_uses_the_new_token() {
        let (sender, mut events) = broadcast::channel(4);
        let wait = wait_for_removal(&mut events, "n1", NO_WAIT, || async { Presence::Present });
        tokio::pin!(wait);
        sender.send("n1".into()).unwrap();
        assert!(futures::poll!(&mut wait).is_pending());

        let (sender, mut events) = broadcast::channel(4);
        let wait = wait_for_removal(&mut events, "n1", NO_WAIT, || async { Presence::Gone });
        tokio::pin!(wait);
        assert!(futures::poll!(&mut wait).is_pending());
        sender.send("n1".into()).unwrap();
        assert!(futures::poll!(&mut wait).is_ready());
    }
}
