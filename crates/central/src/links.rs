//! The nodes connected now (ADR 0023). A node opens a WebSocket to `GET /node/ws`; the
//! binary messages of that WebSocket carry one HTTP/2 connection, on which the central is the
//! client. [`Links`] keeps the client side of each connected node.

use crate::nodes;
use crate::web::Central;
use axum::body::Body;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use fronde_entity::central::nodes::Model as Node;
use fronde_protocol::node::{NODE_PROTOCOL, NODE_PROTOCOL_HEADER};
use futures::{SinkExt as _, StreamExt as _, future::ready};
use hyper::client::conn::http2::{self, SendRequest};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use sea_orm::DatabaseConnection;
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

/// The nodes connected now, by identifier.
pub(crate) struct Links {
    db: DatabaseConnection,
    connected: Mutex<HashMap<String, Link>>,
    /// Tells a connection from the one that replaced it.
    next: AtomicU64,
    /// The identifiers of the nodes whose token was removed or replaced. Aborting the
    /// connection task does not end a relayed browser socket, so the relay tasks listen here,
    /// check their token and close their sockets themselves.
    revoked: broadcast::Sender<String>,
}

struct Link {
    sender: SendRequest<Body>,
    token_digest: String,
    generation: u64,
    /// The task that drives the connection: aborting it closes the connection.
    task: AbortHandle,
}

impl Links {
    pub(crate) fn new(db: DatabaseConnection) -> Self {
        Self {
            db,
            connected: Mutex::default(),
            next: AtomicU64::new(0),
            revoked: broadcast::channel(16).0,
        }
    }

    /// Receives the identifier of each node whose token was removed or replaced.
    pub(crate) fn revocations(&self) -> broadcast::Receiver<String> {
        self.revoked.subscribe()
    }

    /// The HTTP/2 client that holds the node's current token.
    pub(crate) async fn sender(&self, node: &Node) -> Option<SendRequest<Body>> {
        self.connected
            .lock()
            .await
            .get(&node.id)
            .filter(|link| link.token_digest == node.token_digest)
            .map(|link| link.sender.clone())
    }

    /// Closes a connection whose token was replaced, and tells the relayed browser sockets of
    /// the node to check their token. The broadcast does not depend on a link: the link may have
    /// dropped while a relayed socket stayed open. Each relay compares its own token with the
    /// database, so a relay that started with the new token stays open.
    pub(crate) async fn disconnect_revoked(&self, id: &str) -> anyhow::Result<()> {
        let closed = self.close_revoked_link(id).await;
        let _ = self.revoked.send(id.to_owned());
        closed
    }

    async fn close_revoked_link(&self, id: &str) -> anyhow::Result<()> {
        let mut connected = self.connected.lock().await;
        // Check the link under the same lock used to install it, so a stale link cannot
        // register after this check closes a revoked connection.
        if let Some(link) = connected.get(id)
            && nodes::by_digest(&self.db, &link.token_digest)
                .await?
                .is_none()
        {
            link.task.abort();
            connected.remove(id);
        }
        Ok(())
    }

    /// Closes the connection of a node whose row was just removed, and tells the relayed browser
    /// sockets of that node to close. The broadcast does not depend on a link: the link may have
    /// dropped after a relay took its sender.
    pub(crate) async fn disconnect_removed(&self, id: &str) {
        if let Some(link) = self.connected.lock().await.remove(id) {
            link.task.abort();
        }
        let _ = self.revoked.send(id.to_owned());
    }

    /// True when the database no longer holds the token of `node`. Then the relayed browser
    /// sockets of the node are told to close. Another process can remove the node, for example
    /// `fronde-central person remove`.
    async fn removed(&self, node: &Node) -> bool {
        if matches!(self.seen(node).await, Ok(false)) {
            let _ = self.revoked.send(node.id.clone());
            return true;
        }
        false
    }

    /// Runs the HTTP/2 client of `node` on `socket` until the connection ends. A new connection
    /// of the same node replaces this one.
    async fn serve(&self, node: Node, socket: WebSocket) {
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
                sender,
                token_digest: node.token_digest.clone(),
                generation,
                task: task.abort_handle(),
            };
            if let Some(earlier) = connected.insert(node.id.clone(), link) {
                earlier.task.abort();
            }
            task
        };
        tracing::info!("node {} ({}) connected", node.name, node.id);
        let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + PING, PING);
        let ended = loop {
            tokio::select! {
                ended = &mut task => break ended,
                _ = interval.tick() => {
                    // The command line can remove a person from another process.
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
        nodes::seen(&self.db, node).await.inspect_err(|error| {
            tracing::warn!("cannot record when node {} was seen: {error:#}", node.id);
        })
    }
}

/// `GET /node/ws`: a node with a known token and this protocol version connects.
pub(crate) async fn connect(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let version = headers
        .get(NODE_PROTOCOL_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u32>().ok());
    if version != Some(NODE_PROTOCOL) {
        let theirs = version.map_or_else(|| "none".to_owned(), |version| version.to_string());
        let refusal = format!(
            "this central speaks node protocol {NODE_PROTOCOL} and the node speaks {theirs}; \
             update the older of the two"
        );
        return (StatusCode::BAD_REQUEST, refusal).into_response();
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let node = match token {
        Some(token) => nodes::by_token(&central.db, token).await,
        None => Ok(None),
    };
    match node {
        Ok(Some(node)) => upgrade.on_upgrade(move |socket| async move {
            central.links.serve(node, socket).await;
        }),
        Ok(None) => (
            StatusCode::UNAUTHORIZED,
            "the central does not know this node token; it was removed or never paired: link \
             the node again with `fronde link`",
        )
            .into_response(),
        Err(error) => {
            tracing::error!("cannot read the nodes: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the central cannot check the token now; the node tries again",
            )
                .into_response()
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
    use chrono::Utc;

    fn node(id: &str) -> Node {
        Node {
            id: id.into(),
            owner: "maman".into(),
            name: id.into(),
            platform: "linux".into(),
            token_digest: id.into(),
            paired_at: Utc::now(),
            last_seen: None,
        }
    }

    async fn links(directory: &std::path::Path) -> Links {
        Links::new(crate::open(directory).await.unwrap())
    }

    #[tokio::test]
    async fn a_removal_is_broadcast_without_a_connected_link() {
        let directory = tempfile::tempdir().unwrap();
        let links = links(directory.path()).await;
        let mut revocations = links.revocations();
        links.disconnect_removed("n1").await;
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }

    #[tokio::test]
    async fn a_node_removed_by_another_process_is_broadcast() {
        let directory = tempfile::tempdir().unwrap();
        let links = links(directory.path()).await;
        let mut revocations = links.revocations();
        assert!(links.removed(&node("n1")).await);
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }

    #[tokio::test]
    async fn a_replaced_token_is_broadcast_without_a_connected_link() {
        let directory = tempfile::tempdir().unwrap();
        let links = links(directory.path()).await;
        let mut revocations = links.revocations();
        links.disconnect_revoked("n1").await.unwrap();
        assert_eq!(revocations.recv().await.unwrap(), "n1");
    }
}
