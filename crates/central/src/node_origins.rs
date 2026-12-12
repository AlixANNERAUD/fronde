//! One browser origin for each node, `https://<node id>.<node_domain>` (ADR 0023). The pages of a
//! node can reach neither the central's own pages, which stay on `<node_domain>`, nor another
//! node. A page of the central hands the browser over with a one-time token, which the origin of
//! the node exchanges for a cookie of its own.

use crate::web::{COOKIE_LIFETIME, Central, HOST_COOKIE, internal, same_origin};
use crate::{pages, relay, sessions};
use axum::extract::{Query, Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use fronde_link::relay::{cookies, is_websocket, signed_out};
use serde::Deserialize;
use std::sync::Arc;

/// Where the origin of a node exchanges a hand-over token.
const ENTER_PATH: &str = "/central/enter";

/// What the `Host` of a request names.
#[derive(Debug, PartialEq, Eq)]
enum Site {
    /// The central's own pages and the endpoints of the nodes.
    Central,
    /// The origin of the node with this identifier.
    Node(String),
    Unknown,
}

/// True for an identifier as pairing writes it. Only that form names an origin.
pub(crate) fn is_node_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

/// Hosts assigned to nodes are reserved even before pairing. Both names are lowercase.
pub(crate) fn node_id<'a>(domain: &str, host: &'a str) -> Option<&'a str> {
    host.strip_suffix(domain)?
        .strip_suffix('.')
        .filter(|id| is_node_id(id))
}

/// The host and port of the request.
fn authority(headers: &HeaderMap, uri: &Uri) -> Option<Authority> {
    // Two `Host` headers could be read one way here and another way by the node.
    if headers.get_all(header::HOST).iter().count() > 1 {
        return None;
    }
    let authority = match headers.get(header::HOST) {
        Some(host) => host.to_str().ok()?.parse::<Authority>().ok()?,
        // An HTTP/2 request names its host in its address.
        None => uri.authority()?.clone(),
    };
    (!authority.as_str().contains('@')).then_some(authority)
}

fn site(domain: &str, headers: &HeaderMap, uri: &Uri) -> Site {
    let Some(authority) = authority(headers, uri) else {
        return Site::Unknown;
    };
    let host = authority.host().to_ascii_lowercase();
    if host == domain {
        return Site::Central;
    }
    match node_id(domain, &host) {
        Some(label) => Site::Node(label.to_owned()),
        None => Site::Unknown,
    }
}

/// `:port` when the browser's address of this request has a port.
fn port(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<Authority>().ok())
        .and_then(|authority| authority.port_u16())
        .map(|port| format!(":{port}"))
        .unwrap_or_default()
}

/// The person's page on the central, from any origin.
fn central_page(domain: &str, headers: &HeaderMap) -> String {
    format!("https://{domain}{}/central/", port(headers))
}

/// The address that opens the node `id` with `token`.
pub(crate) fn enter_address(domain: &str, headers: &HeaderMap, id: &str, token: &str) -> String {
    format!(
        "https://{id}.{domain}{}{ENTER_PATH}?token={token}",
        port(headers)
    )
}

/// True when the browser sent two cookies named `name`. A browser keeps one cookie of a `__Host-`
/// name for a host, so a second one was planted.
fn duplicated(headers: &HeaderMap, name: &str) -> bool {
    cookies(headers, name).nth(1).is_some()
}

fn duplicate_cookie() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Html(pages::message(pages::DUPLICATE_COOKIE)),
    )
        .into_response()
}

/// Serves the central's own host as usual, serves the origin of each node here, and refuses every
/// other host.
pub(crate) async fn by_host(
    State(central): State<Arc<Central>>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(domain) = central.node_domain.clone() else {
        return next.run(request).await;
    };
    let site = site(&domain, request.headers(), request.uri());
    // The checks of `Origin` compare it with `Host`.
    if !request.headers().contains_key(header::HOST)
        && let Some(host) = request
            .uri()
            .authority()
            .and_then(|authority| authority.as_str().parse().ok())
    {
        request.headers_mut().insert(header::HOST, host);
    }
    match site {
        Site::Central if duplicated(request.headers(), HOST_COOKIE) => duplicate_cookie(),
        Site::Central => next.run(request).await,
        Site::Node(id) => node(central, &domain, &id, request).await,
        Site::Unknown => (
            StatusCode::MISDIRECTED_REQUEST,
            "this central does not serve this host",
        )
            .into_response(),
    }
}

/// Every path of the central's own host that no page of the central has.
pub(crate) async fn central_fallback(request: Request) -> Response {
    if request.uri().path() == "/" {
        return Redirect::to("/central/").into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

/// A request to the origin of the node `id`: relayed to that node only, and only with the session
/// cookie of this origin.
async fn node(central: Arc<Central>, domain: &str, id: &str, request: Request) -> Response {
    let path = request.uri().path();
    if path == ENTER_PATH {
        return enter(&central, domain, id, request).await;
    }
    if path == "/central" || path == "/central/" {
        return Redirect::to(&central_page(domain, request.headers())).into_response();
    }
    if path.starts_with("/central/") || path.starts_with("/node/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let websocket = is_websocket(request.headers());
    // The interface of a node comes here when its session ended: the central signs in, not the
    // node.
    if path == "/sign-in" && !websocket {
        return sign_in(domain, request.headers());
    }
    // Subscribed before the checks, so that no sign-out and no removal is missed.
    let closing = websocket.then(|| relay::Closing::subscribe(&central));
    if duplicated(request.headers(), sessions::COOKIE) {
        return duplicate_cookie();
    }
    let value = cookies(request.headers(), sessions::COOKIE)
        .next()
        .map(str::to_owned);
    let session = match &value {
        Some(value) => match sessions::find(&central.db, value, id).await {
            Ok(session) => session,
            Err(error) => return internal(error),
        },
        None => None,
    };
    let (Some(session), Some(value)) = (session, value) else {
        if websocket {
            return signed_out(request).await;
        }
        return Redirect::to("/sign-in").into_response();
    };
    // The nodes and the central are one site for a browser, so `SameSite` does not stop the page
    // of another node from sending this cookie.
    let reads = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if (websocket || !reads || request.headers().contains_key(header::ORIGIN))
        && !same_origin(request.headers(), central.secure_cookie)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let cookie = session
        .renewed
        .then(|| central.cookie(sessions::COOKIE, &value, COOKIE_LIFETIME));
    relay::to_node(
        central,
        request,
        relay::Relayed {
            person: session.person,
            node: session.node,
            closing,
            own_origin: true,
            cookie,
        },
    )
    .await
}

/// `/sign-in` on the origin of a node: a page goes to the central, and a script gets `401`, which
/// it can read. A redirect to another origin would only fail its request.
fn sign_in(domain: &str, headers: &HeaderMap) -> Response {
    let navigation = headers
        .get("sec-fetch-mode")
        .is_none_or(|mode| mode.as_bytes() == b"navigate");
    if navigation {
        Redirect::to(&central_page(domain, headers)).into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

#[derive(Deserialize)]
struct Enter {
    token: String,
}

/// `GET /central/enter?token=…` on the origin of a node: the hand-over token becomes the cookie
/// of that origin.
async fn enter(central: &Central, domain: &str, id: &str, request: Request) -> Response {
    let (request, _) = request.into_parts();
    // The redirect from the central's page is same-site. A link that another site or an
    // application holds must not sign this browser in to a node that its sender chose, and a
    // client that does not say where the request comes from is refused.
    let from_central = request
        .headers
        .get("sec-fetch-site")
        .is_some_and(|site| matches!(site.as_bytes(), b"same-site" | b"same-origin"));
    let session = match Query::<Enter>::try_from_uri(&request.uri) {
        Ok(Query(Enter { token })) if request.method == Method::GET && from_central => {
            sessions::enter(&central.db, &token, id).await
        }
        _ => Ok(None),
    };
    match session {
        Ok(Some(value)) => (
            [
                (
                    header::SET_COOKIE,
                    central.cookie(sessions::COOKIE, &value, COOKIE_LIFETIME),
                ),
                (
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-store"),
                ),
            ],
            Redirect::to("/"),
        )
            .into_response(),
        Ok(None) => Redirect::to(&central_page(domain, &request.headers)).into_response(),
        Err(error) => internal(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    const ID: &str = "7f6c3b1a-52a4-4d0e-9a51-0c2b8f3d6e11";

    #[test]
    fn a_host_names_the_central_or_one_node() {
        let site = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            super::site("central.example", &headers, &Uri::from_static("/"))
        };
        assert_eq!(site("central.example"), Site::Central);
        assert_eq!(site("Central.Example:8443"), Site::Central);
        assert_eq!(
            site(&format!("{ID}.central.example:8443")),
            Site::Node(ID.to_owned())
        );
        assert_eq!(
            site(&format!("{}.CENTRAL.example", ID.to_uppercase())),
            Site::Node(ID.to_owned())
        );
        for other in [
            "localhost:8485".to_owned(),
            "127.0.0.1".to_owned(),
            "other.example".to_owned(),
            "xcentral.example".to_owned(),
            "central.example.".to_owned(),
            "fronde.central.example".to_owned(),
            "maman@central.example".to_owned(),
            format!("{ID}central.example"),
            format!("x.{ID}.central.example"),
            format!("{ID}.central.example.other.example"),
            format!("{}.central.example", ID.replace('-', "")),
        ] {
            assert_eq!(site(&other), Site::Unknown, "{other}");
        }
        let mut twice = HeaderMap::new();
        for _ in 0..2 {
            twice.append(header::HOST, HeaderValue::from_static("central.example"));
        }
        assert_eq!(
            super::site("central.example", &twice, &Uri::from_static("/")),
            Site::Unknown
        );
    }
}
