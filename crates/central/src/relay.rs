//! Sends a signed-in person's requests to their node over the node's HTTP/2 connection
//! (ADR 0023). A WebSocket of the browser becomes an extended CONNECT stream (RFC 8441), and the
//! central copies its bytes in the two directions.

use crate::web::{COOKIE, Central, HOST_COOKIE, NODE_COOKIE, cookie_value, cookies};
use crate::{nodes, pages, sessions};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use fronde_entity::central::nodes::Model as Node;
use fronde_entity::central::people::Model as Person;
use fronde_link::relay::{
    RelayError, forward, forward_to_own_origin, forward_websocket, is_websocket, signed_out,
};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::broadcast;

/// How often an open browser socket checks for changes made from the command line.
const SIGN_IN_CHECK: Duration = Duration::from_secs(20);

/// The cookies of the central, which a node never needs.
const PRIVATE: [&str; 4] = [COOKIE, NODE_COOKIE, HOST_COOKIE, sessions::COOKIE];

/// The events that close a relayed browser socket. Subscribed before the sign-in is checked, so
/// that none is missed.
pub(crate) struct Closing {
    sign_outs: broadcast::Receiver<String>,
    revocations: broadcast::Receiver<String>,
}

impl Closing {
    pub(crate) fn subscribe(central: &Central) -> Self {
        Self {
            sign_outs: central.signed_out.subscribe(),
            revocations: central.links.revocations(),
        }
    }
}

/// What the central decided about a request that it relays.
pub(crate) struct Relayed {
    pub person: Person,
    pub node: Node,
    /// For a WebSocket.
    pub closing: Option<Closing>,
    /// The node has a browser origin of its own.
    pub own_origin: bool,
    /// The `Set-Cookie` header that keeps the browser signed in.
    pub cookie: Option<HeaderValue>,
}

/// Every path that is not the central's, when the nodes share its origin: sent to the node the
/// person chose.
pub(crate) async fn relay(State(central): State<Arc<Central>>, request: Request) -> Response {
    let websocket = is_websocket(request.headers());
    let closing = websocket.then(|| Closing::subscribe(&central));
    let Some(person) = central.signed_in(request.headers()).await else {
        if websocket {
            return signed_out(request).await;
        }
        return Redirect::to("/central/sign-in").into_response();
    };
    let nodes = match nodes::of(&central.db, &person.name).await {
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
    let Some(node) = chosen(&nodes, request.headers()).cloned() else {
        return Redirect::to("/central/").into_response();
    };
    let cookie = Some(central.sign_in_cookie(&person));
    let relayed = Relayed {
        person,
        node,
        closing,
        own_origin: false,
        cookie,
    };
    to_node(central, request, relayed).await
}

/// Sends the signed-in person's request to their node.
pub(crate) async fn to_node(central: Arc<Central>, request: Request, relayed: Relayed) -> Response {
    let Relayed {
        person,
        node,
        closing,
        own_origin,
        cookie,
    } = relayed;
    // Refused at once: nothing is queued for a node that is not connected.
    let registered = nodes::registered(&node);
    let Some(connection) = central.links.connection(&registered).await else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Html(pages::offline(&node.name)),
        )
            .into_response();
    };
    if let Some(Closing {
        mut sign_outs,
        revocations,
    }) = closing
    {
        if !crate::web::same_origin(request.headers(), central.secure_cookie) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let closed = {
            let central = central.clone();
            async move {
                tokio::select! {
                    () = wait_for_name(&mut sign_outs, &person.name) => {}
                    () = central.links.removal(revocations, &registered) => {}
                    () = wait_for_cookie_change(&central.db, &person) => {}
                }
            }
        };
        let mut response = forward_websocket(connection.sender, request, &PRIVATE, closed)
            .await
            .unwrap_or_else(unreachable_node);
        if let Some(cookie) = cookie {
            response.headers_mut().append(header::SET_COOKIE, cookie);
        }
        return response;
    }
    let mut response = if own_origin {
        forward_to_own_origin(connection.sender, request, &PRIVATE).await
    } else {
        forward(connection.sender, request, &PRIVATE).await
    }
    .unwrap_or_else(unreachable_node);
    let headers = response.headers_mut();
    if let Some(cookie) = cookie {
        headers.append(header::SET_COOKIE, cookie);
    }
    headers.append(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    response
}

fn unreachable_node(error: RelayError) -> Response {
    tracing::debug!("a request to a node failed: {error}");
    (
        StatusCode::BAD_GATEWAY,
        Html(pages::message(pages::UNAVAILABLE)),
    )
        .into_response()
}

/// Only a browser without a choice can default to the sole node. An open tab may still
/// be sending requests for a node the person removed.
pub(crate) fn chosen<'a>(nodes: &'a [Node], headers: &HeaderMap) -> Option<&'a Node> {
    let mut choices = cookies(headers, NODE_COOKIE);
    match (choices.next(), choices.next(), nodes) {
        (None, None, [only]) => Some(only),
        (Some(id), None, _) if !id.is_empty() => nodes.iter().find(|node| node.id == id),
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Version;
    use fronde_link::relay::for_node;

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

    #[tokio::test]
    async fn a_relay_is_present_only_while_its_token_is_in_the_database() {
        use fronde_link::registry::{Presence, presence};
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
        let store = nodes::NodeStore(db.clone());
        assert_eq!(presence(&store, &old).await, Presence::Present);

        request.code = nodes::new_code(&db, "maman").await.unwrap();
        let new = nodes::pair(&db, &request).await.unwrap().unwrap().token;
        let new = nodes::by_token(&db, &new)
            .await
            .unwrap()
            .unwrap()
            .token_digest;
        assert_eq!(presence(&store, &new).await, Presence::Present);
        assert_eq!(presence(&store, &old).await, Presence::Gone);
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
        for_node(&mut parts, &PRIVATE);
        assert_eq!(parts.uri, "http://central.example/t/2?x=1");
        assert!(parts.headers.get(header::COOKIE).is_none());
        assert_eq!(parts.headers[header::HOST], "central.example");
        assert!(parts.headers.get(header::CONNECTION).is_none());
        assert!(parts.headers.get("x-private").is_none());
        assert_eq!(parts.version, Version::HTTP_2);
    }

    #[test]
    fn only_an_absent_selection_can_default_to_the_sole_node() {
        fn choice<'a>(nodes: &'a [Node], cookies: &[&'static str]) -> Option<&'a str> {
            let mut headers = HeaderMap::new();
            for cookie in cookies {
                headers.append(header::COOKIE, HeaderValue::from_static(cookie));
            }
            chosen(nodes, &headers).map(|node| node.id.as_str())
        }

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
        assert_eq!(choice(&[], &[]), None);
        assert_eq!(choice(&one, &[]), Some("a"));
        assert_eq!(choice(&one, &["theme=dark"]), Some("a"));
        assert_eq!(choice(&two, &[]), None);
        assert_eq!(choice(&one, &["fronde_node=a"]), Some("a"));
        assert_eq!(choice(&two, &["fronde_node=b"]), Some("b"));

        for cookie in [
            "fronde_node=b",
            "fronde_node=",
            "fronde_node=a; fronde_node=a",
            "fronde_node=a; fronde_node=b",
            "fronde_node=b; fronde_node=a",
        ] {
            assert_eq!(choice(&one, &[cookie]), None, "{cookie}");
        }
        assert_eq!(choice(&two, &["fronde_node=a", "fronde_node=b"]), None);
    }
}
