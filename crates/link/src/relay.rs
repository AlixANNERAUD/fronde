//! Sends a browser's requests to a connected node over the node's HTTP/2 connection (ADR 0023).
//! A WebSocket of the browser becomes an extended CONNECT stream (RFC 8441), and the bytes are
//! copied in the two directions. The caller has already signed the owner in.

use axum::body::Body;
use axum::extract::FromRequestParts;
use axum::extract::Request;
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::http::request::Parts;
use axum::http::{Extensions, HeaderMap, HeaderValue, Method, StatusCode, Uri, Version, header};
use axum::response::{IntoResponse, Response};
use fronde_protocol::CLOSE_SIGNED_OUT;
use hyper::client::conn::http2::SendRequest;
use hyper_util::rt::TokioIo;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;

/// Why a relayed request did not reach the node.
pub use hyper::Error as RelayError;

/// The headers that belong to one HTTP/1.1 connection, which HTTP/2 forbids.
const HOP_BY_HOP: [header::HeaderName; 6] = [
    header::CONNECTION,
    header::UPGRADE,
    header::TRANSFER_ENCODING,
    header::TE,
    header::HeaderName::from_static("keep-alive"),
    header::HeaderName::from_static("proxy-connection"),
];

/// The values of the cookies named `name` in `headers`.
pub fn cookies<'a>(headers: &'a HeaderMap, name: &'a str) -> impl Iterator<Item = &'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(move |(cookie, _)| *cookie == name)
        .map(|(_, value)| value)
}

pub fn is_websocket(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// Whether the percent-decoded path `path` names the service worker `sw.js`. A node's service
/// worker would answer pages from its cache, which hides the pages of the side that relays.
pub fn is_service_worker(path: &str) -> bool {
    // The node's file server ignores empty and `.` segments, so `//sw.js` names `sw.js` too.
    let file: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    file.join("/").eq_ignore_ascii_case("sw.js")
}

/// Accepts the WebSocket of a browser that is not signed in, and closes it with the code that
/// tells the page to sign in, as a node does.
pub async fn signed_out(request: Request) -> Response {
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

/// Sends `request` to the node and gives its answer back as it comes, without its cookies.
/// `private` names the cookies that the node must not get.
pub async fn forward(
    sender: SendRequest<Body>,
    request: Request,
    private: &[&str],
) -> Result<Response, hyper::Error> {
    let (mut parts, body) = request.into_parts();
    for_node(&mut parts, private);
    send(sender, axum::http::Request::from_parts(parts, body)).await
}

/// Relays the browser's WebSocket of `request` to the node. The two sides stay connected until
/// one closes or until `closed` ends.
pub async fn forward_websocket<F>(
    sender: SendRequest<Body>,
    mut request: Request,
    private: &[&str],
    closed: F,
) -> Result<Response, hyper::Error>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let mut switching = match create_response_with_body(&request, Body::empty) {
        Ok(response) => response,
        Err(error) => return Ok((StatusCode::BAD_REQUEST, error.to_string()).into_response()),
    };
    let browser = hyper::upgrade::on(&mut request);
    let (mut parts, _) = request.into_parts();
    for_node(&mut parts, private);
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
    .await?;
    if response.status() != StatusCode::OK {
        return Ok(response);
    }
    if let Some(protocol) = response.headers().get(header::SEC_WEBSOCKET_PROTOCOL) {
        switching
            .headers_mut()
            .insert(header::SEC_WEBSOCKET_PROTOCOL, protocol.clone());
    }
    let node = hyper::upgrade::on(&mut response);
    tokio::spawn(async move {
        match tokio::try_join!(browser, node) {
            Ok((browser, node)) => {
                let (mut browser, mut node) = (TokioIo::new(browser), TokioIo::new(node));
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut browser, &mut node) => {}
                    () = closed => {}
                }
            }
            Err(error) => tracing::debug!("a relayed WebSocket did not open: {error}"),
        }
    });
    Ok(switching)
}

/// Makes the browser's request one for the node's HTTP/2 connection: no header of the browser's
/// connection, none of the `private` cookies, an absolute address, and none of the extensions
/// the server added.
pub fn for_node(parts: &mut Parts, private: &[&str]) {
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
    // The node never needs the sign-in cookie of the side that relays.
    let kept: Vec<String> = parts
        .headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .map(str::trim)
        .filter(|pair| {
            pair.split_once('=')
                .is_none_or(|(name, _)| !private.contains(&name))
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
        .unwrap_or("node");
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    parts.uri = Uri::builder()
        .scheme("http")
        .authority(host)
        .path_and_query(path)
        .build()
        .or_else(|_| {
            Uri::builder()
                .scheme("http")
                .authority("node")
                .path_and_query(path)
                .build()
        })
        .unwrap_or_default();
    parts.version = Version::HTTP_2;
    parts.extensions = Extensions::new();
}

/// Sends `request` to the node. The node's pages share a browser with the side that relays, so
/// the node sets no cookie there and installs no service worker.
async fn send(
    mut sender: SendRequest<Body>,
    request: axum::http::Request<Body>,
) -> Result<Response, hyper::Error> {
    // A browser marks the fetch of a service worker's script with this header, whatever its
    // path.
    if request.headers().contains_key("service-worker") {
        return Ok(StatusCode::NOT_FOUND.into_response());
    }
    sender.ready().await?;
    let mut response = sender.send_request(request).await?;
    let headers = response.headers_mut();
    headers.remove(header::SET_COOKIE);
    headers.remove("service-worker-allowed");
    Ok(response.map(Body::new))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper_util::rt::TokioExecutor;

    /// A node that tries to set a cookie and to widen a service worker.
    async fn node() -> SendRequest<Body> {
        let (near, far) = tokio::io::duplex(64 * 1024);
        let service = hyper::service::service_fn(|_| async {
            let response = axum::http::Response::builder()
                .header(header::SET_COOKIE, "fronde_session=planted")
                .header(header::SET_COOKIE, "other=planted")
                .header("service-worker-allowed", "/")
                .header("x-kept", "1")
                .body(Body::from("page"))
                .unwrap();
            Ok::<_, std::convert::Infallible>(response)
        });
        tokio::spawn(
            hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .serve_connection(TokioIo::new(far), service),
        );
        let (sender, connection) =
            hyper::client::conn::http2::handshake(TokioExecutor::new(), TokioIo::new(near))
                .await
                .unwrap();
        tokio::spawn(connection);
        sender
    }

    fn request(name: &str, value: &str) -> Request {
        axum::http::Request::builder()
            .uri("/evil.js")
            .header(header::HOST, "node.example")
            .header(name, value)
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn a_relayed_answer_sets_no_cookie() {
        let response = forward(node().await, request("accept", "*/*"), &[])
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-kept"], "1");
        assert!(!response.headers().contains_key(header::SET_COOKIE));
        assert!(!response.headers().contains_key("service-worker-allowed"));
    }

    #[tokio::test]
    async fn the_script_of_a_service_worker_is_not_relayed() {
        let response = forward(node().await, request("service-worker", "script"), &[])
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
