//! Sends a signed-in person's requests to their node over the node's HTTP/2 connection
//! (ADR 0023). A WebSocket of the browser becomes an extended CONNECT stream (RFC 8441), and the
//! central copies its bytes in the two directions.

use crate::pages;
use crate::web::{COOKIE, Central, NODE_COOKIE, cookie_value, cookies};
use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri, Version, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use fronde_entity::central::nodes::Model as Node;
use fronde_entity::central::people::Model as Person;
use fronde_protocol::CLOSE_SIGNED_OUT;
use hyper::client::conn::http2::SendRequest;
use hyper_util::rt::TokioIo;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;

/// How often an open browser socket checks for changes made from the command line.
const SIGN_IN_CHECK: Duration = Duration::from_secs(20);

/// The headers that belong to one HTTP/1.1 connection, which HTTP/2 forbids.
const HOP_BY_HOP: [header::HeaderName; 6] = [
    header::CONNECTION,
    header::UPGRADE,
    header::TRANSFER_ENCODING,
    header::TE,
    header::HeaderName::from_static("keep-alive"),
    header::HeaderName::from_static("proxy-connection"),
];

/// Every path that is not the central's: sent to the node the person chose.
pub(crate) async fn relay(State(central): State<Arc<Central>>, request: Request) -> Response {
    let websocket = is_websocket(request.headers());
    let sign_out_events = websocket.then(|| central.signed_out.subscribe());
    let revocations = websocket.then(|| central.links.revocations());
    let Some(person) = central.signed_in(request.headers()).await else {
        if websocket {
            return signed_out(request).await;
        }
        return Redirect::to("/central/sign-in").into_response();
    };
    let nodes = match crate::nodes::of(&central.db, &person.name).await {
        Ok(nodes) => nodes,
        Err(error) => {
            tracing::error!("cannot read the nodes: {error:#}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(pages::message(pages::UNAVAILABLE)),
            )
                .into_response();
        }
    };
    let Some(node) = chosen(&nodes, request.headers()) else {
        return Redirect::to("/central/").into_response();
    };
    // Refused at once: nothing is queued for a node that is not connected.
    let Some(sender) = central.links.sender(node).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Html(pages::offline(&node.name)),
        )
            .into_response();
    };
    if let (Some(signed_out), Some(revoked)) = (sign_out_events, revocations) {
        if !crate::web::same_origin(request.headers(), central.secure_cookie) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let cookie = central.sign_in_cookie(&person);
        let mut response =
            relay_websocket(sender, request, signed_out, revoked, node, central, person).await;
        response.headers_mut().append(header::SET_COOKIE, cookie);
        return response;
    }
    let mut response = relay_request(sender, request).await;
    let headers = response.headers_mut();
    headers.append(header::SET_COOKIE, central.sign_in_cookie(&person));
    headers.append(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    response
}

/// The node a browser shows: the one its node cookie names, else the person's only node.
pub(crate) fn chosen<'a>(nodes: &'a [Node], headers: &HeaderMap) -> Option<&'a Node> {
    cookies(headers, NODE_COOKIE)
        .find_map(|id| nodes.iter().find(|node| node.id == id))
        .or(match nodes {
            [only] => Some(only),
            _ => None,
        })
}

fn is_websocket(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// Accepts the WebSocket of a browser that is not signed in, and closes it with the code that
/// tells the page to sign in, as a node does.
async fn signed_out(request: Request) -> Response {
    let (mut parts, _) = request.into_parts();
    match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
        Ok(upgrade) => upgrade.on_upgrade(|mut socket| async move {
            let close = CloseFrame {
                code: CLOSE_SIGNED_OUT,
                reason: "".into(),
            };
            let _ = socket.send(Message::Close(Some(close))).await;
        }),
        Err(rejection) => rejection.into_response(),
    }
}

async fn relay_request(sender: SendRequest<Body>, request: Request) -> Response {
    let (mut parts, body) = request.into_parts();
    for_node(&mut parts);
    send(sender, axum::http::Request::from_parts(parts, body)).await
}

async fn relay_websocket(
    sender: SendRequest<Body>,
    mut request: Request,
    mut signed_out: broadcast::Receiver<String>,
    mut revoked: broadcast::Receiver<String>,
    chosen_node: &Node,
    central: Arc<Central>,
    person: Person,
) -> Response {
    let mut switching = match create_response_with_body(&request, Body::empty) {
        Ok(response) => response,
        Err(error) => return (StatusCode::BAD_REQUEST, error.to_string()).into_response(),
    };
    let browser = hyper::upgrade::on(&mut request);
    let (mut parts, _) = request.into_parts();
    for_node(&mut parts);
    // Neither side may agree on an extension: the bytes pass through unchanged.
    for name in [header::SEC_WEBSOCKET_KEY, header::SEC_WEBSOCKET_EXTENSIONS] {
        parts.headers.remove(name);
    }
    parts.method = Method::CONNECT;
    parts
        .extensions
        .insert(hyper::ext::Protocol::from_static("websocket"));
    let mut response = send(
        sender,
        axum::http::Request::from_parts(parts, Body::empty()),
    )
    .await;
    if response.status() != StatusCode::OK {
        return response;
    }
    if let Some(protocol) = response.headers().get(header::SEC_WEBSOCKET_PROTOCOL) {
        switching
            .headers_mut()
            .insert(header::SEC_WEBSOCKET_PROTOCOL, protocol.clone());
    }
    let node = hyper::upgrade::on(&mut response);
    let (node_id, token_digest) = (chosen_node.id.clone(), chosen_node.token_digest.clone());
    tokio::spawn(async move {
        match tokio::try_join!(browser, node) {
            Ok((browser, node)) => {
                let (mut browser, mut node) = (TokioIo::new(browser), TokioIo::new(node));
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut browser, &mut node) => {}
                    _ = wait_for_name(&mut signed_out, &person.name) => {}
                    _ = wait_for_removal(&mut revoked, &node_id, SIGN_IN_CHECK, || {
                        node_presence(&central.db, &token_digest)
                    }) => {}
                    _ = wait_for_cookie_change(&central.db, &person) => {}
                }
            }
            Err(error) => tracing::debug!("a relayed WebSocket did not open: {error}"),
        }
    });
    switching
}

/// Returns when `events` carries `name`. A lagged receiver keeps waiting: a missed event of
/// another name must not close this socket.
async fn wait_for_name(events: &mut broadcast::Receiver<String>, name: &str) {
    loop {
        match events.recv().await {
            Ok(event) if event == name => return,
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Whether the node row that holds a relay's token still exists.
#[derive(Debug, PartialEq, Eq)]
enum Presence {
    Present,
    Gone,
    /// The database could not answer.
    Unknown,
}

/// Looks for the node row that holds `token_digest`. A relay compares its own token with the
/// database, so a node that paired again closes only the relays that use the replaced token.
async fn node_presence(db: &sea_orm::DatabaseConnection, token_digest: &str) -> Presence {
    match crate::nodes::by_digest(db, token_digest).await {
        Ok(Some(_)) => Presence::Present,
        Ok(None) => Presence::Gone,
        Err(error) => {
            tracing::warn!("cannot check whether a relayed node still exists: {error:#}");
            Presence::Unknown
        }
    }
}

/// Returns when `events` closes or when `check` says that the node row of this relay is gone.
/// An event for `id` and a lagged receiver both start a check: the event of a node that paired
/// again must not close a relay that uses the new token, and a missed removal must not be
/// ignored, because no other check would close the socket. When a check cannot tell, the wait
/// repeats it every `retry`, until a check succeeds.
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

async fn wait_for_cookie_change(db: &sea_orm::DatabaseConnection, person: &Person) {
    let cookie = cookie_value(person);
    let mut checks =
        tokio::time::interval_at(tokio::time::Instant::now() + SIGN_IN_CHECK, SIGN_IN_CHECK);
    loop {
        checks.tick().await;
        match crate::people::find(db, &person.name).await {
            Ok(current) => {
                let valid = current.is_some_and(|current| {
                    cookie_value(&current)
                        .as_bytes()
                        .ct_eq(cookie.as_bytes())
                        .into()
                });
                if !valid {
                    return;
                }
            }
            Err(error) => tracing::warn!("cannot recheck a browser sign-in: {error:#}"),
        }
    }
}

/// Makes the browser's request one for the node's HTTP/2 connection: no header of the browser's
/// connection, no cookie of the central's, an absolute address, and none of the extensions the
/// central's server added.
fn for_node(parts: &mut Parts) {
    let connection: Vec<String> = parts
        .headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|name| name.trim().to_owned())
        .collect();
    for name in connection {
        parts.headers.remove(name.as_str());
    }
    for name in &HOP_BY_HOP {
        parts.headers.remove(name);
    }
    // The node never needs the central's sign-in cookie.
    let kept: Vec<String> = parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| {
            pair.split_once('=')
                .is_none_or(|(name, _)| name != COOKIE && name != NODE_COOKIE)
        })
        .map(str::to_owned)
        .collect();
    parts.headers.remove(header::COOKIE);
    if let Ok(cookie) = HeaderValue::from_str(&kept.join("; "))
        && !kept.is_empty()
    {
        parts.headers.insert(header::COOKIE, cookie);
    }
    // HTTP/2 needs a scheme and an authority. The `Host` header stays too: the node checks a
    // page's origin against it.
    let host = parts
        .headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .unwrap_or("central");
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    parts.uri = Uri::builder()
        .scheme("http")
        .authority(host)
        .path_and_query(path)
        .build()
        .or_else(|_| {
            Uri::builder()
                .scheme("http")
                .authority("central")
                .path_and_query(path)
                .build()
        })
        .unwrap_or_default();
    parts.version = Version::HTTP_2;
    parts.extensions = Extensions::new();
}

/// Sends `request` to the node, and its answer back as it comes.
async fn send(mut sender: SendRequest<Body>, request: axum::http::Request<Body>) -> Response {
    let sent = match sender.ready().await {
        Ok(()) => sender.send_request(request).await,
        Err(error) => Err(error),
    };
    match sent {
        Ok(response) => response.map(Body::new),
        Err(error) => {
            tracing::debug!("a request to a node failed: {error}");
            (
                StatusCode::BAD_GATEWAY,
                Html(pages::message(pages::UNAVAILABLE)),
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn missed_sign_out_events_do_not_close_another_persons_socket() {
        let (sender, mut events) = broadcast::channel(1);
        sender.send("papa".into()).unwrap();
        sender.send("papa".into()).unwrap();

        let sign_out = wait_for_name(&mut events, "maman");
        tokio::pin!(sign_out);
        assert!(futures::poll!(&mut sign_out).is_pending());

        sender.send("maman".into()).unwrap();
        assert!(futures::poll!(&mut sign_out).is_ready());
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

    #[tokio::test]
    async fn a_relay_is_present_only_while_its_token_is_in_the_database() {
        use crate::nodes;
        use fronde_protocol::node::PairRequest;

        let directory = tempfile::tempdir().unwrap();
        let db = crate::open(directory.path()).await.unwrap();
        crate::people::add(&db, "maman").await.unwrap();
        let mut request = PairRequest {
            code: String::new(),
            node_id: uuid::Uuid::new_v4().to_string(),
            name: "laptop".into(),
            platform: "linux".into(),
        };
        request.code = nodes::new_code(&db, "maman").await.unwrap();
        let old = nodes::pair(&db, &request).await.unwrap().unwrap().token;
        let old = nodes::by_token(&db, &old)
            .await
            .unwrap()
            .unwrap()
            .token_digest;
        assert_eq!(node_presence(&db, &old).await, Presence::Present);

        request.code = nodes::new_code(&db, "maman").await.unwrap();
        let new = nodes::pair(&db, &request).await.unwrap().unwrap().token;
        let new = nodes::by_token(&db, &new)
            .await
            .unwrap()
            .unwrap()
            .token_digest;
        assert_eq!(node_presence(&db, &new).await, Presence::Present);
        assert_eq!(node_presence(&db, &old).await, Presence::Gone);
    }

    #[test]
    fn the_node_gets_no_central_cookie_and_no_connection_header() {
        let request = axum::http::Request::builder()
            .uri("/t/2?x=1")
            .header(header::HOST, "central.example")
            .header(header::CONNECTION, "keep-alive, x-private")
            .header("x-private", "1")
            .header(header::COOKIE, "fronde_central=maman.ab; fronde_node=n1")
            .body(())
            .unwrap();
        let (mut parts, ()) = request.into_parts();
        for_node(&mut parts);
        assert_eq!(parts.uri, "http://central.example/t/2?x=1");
        assert!(parts.headers.get(header::COOKIE).is_none());
        assert_eq!(parts.headers[header::HOST], "central.example");
        assert!(parts.headers.get(header::CONNECTION).is_none());
        assert!(parts.headers.get("x-private").is_none());
        assert_eq!(parts.version, Version::HTTP_2);
    }

    #[test]
    fn a_person_with_one_node_needs_no_cookie() {
        let node = |id: &str| Node {
            id: id.into(),
            owner: "maman".into(),
            name: id.into(),
            platform: "linux".into(),
            token_digest: id.into(),
            paired_at: chrono::Utc::now(),
            last_seen: None,
        };
        let one = [node("a")];
        let two = [node("a"), node("b")];
        let none = HeaderMap::new();
        let mut b = HeaderMap::new();
        b.insert(header::COOKIE, HeaderValue::from_static("fronde_node=b"));
        assert_eq!(chosen(&one, &none).map(|n| n.id.as_str()), Some("a"));
        assert_eq!(chosen(&two, &none).map(|n| n.id.as_str()), None);
        assert_eq!(chosen(&two, &b).map(|n| n.id.as_str()), Some("b"));
        assert_eq!(chosen(&one, &b).map(|n| n.id.as_str()), Some("a"));
    }
}
