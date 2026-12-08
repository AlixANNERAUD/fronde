//! The HTTP gateway for a service's approved origins.

use crate::{Gate, bearer};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use fronde_db::DatabaseConnection;
use fronde_db::master_key::Backends;
use fronde_db::services::{self, journal};
use fronde_hub::Hub;
use fronde_hub::config::is_valid_name;
use fronde_hub::mcp::McpCaller;
use fronde_hub::origin::Origin;
use fronde_hub::services::{BROWSER_REQUIRED, credential_headers, direct_client, is_hop_header};
use futures::{StreamExt as _, stream};
use http_body::Body as _;
use reqwest::Url;
use std::io;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

struct Gateway {
    database: DatabaseConnection,
    backends: Option<Backends>,
    gate: Arc<Gate>,
}

pub(super) fn router(hub: &Hub, gate: Arc<Gate>) -> Router {
    Router::new()
        .route("/s/{*target}", any(handle))
        .with_state(Arc::new(Gateway {
            database: hub.db.clone(),
            backends: hub.config.master_key_backends().ok(),
            gate,
        }))
}

const UPSTREAM_HINT: &str =
    "The service may need new credentials. Run fronde services add to update them.";
const LEASE_HINT: &str = "Run fronde lease <service> --plan plan.md --max N from a thread.";
const EXPIRED_LEASE_HINT: &str = concat!(
    "The write lease expired. ",
    "Run fronde lease <service> --plan plan.md --max N from a thread."
);
const USED_LEASE_HINT: &str = concat!(
    "The write lease has no writes left. ",
    "Run fronde lease <service> --plan plan.md --max N from a thread."
);
const UNAVAILABLE: &str =
    "The gateway could not reach the service. Check its origin and try again.";

type Refusal = (StatusCode, &'static str);

struct Target<'a> {
    service: &'a str,
    authority: &'a str,
    path: String,
}

async fn handle(State(gateway): State<Arc<Gateway>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let path = path.strip_prefix("/s/").unwrap_or_default();
    let bearer = bearer(request.headers());
    let (token, target) = match bearer {
        Some(token) => (token, path),
        None => path.split_once('/').unwrap_or((path, "")),
    };
    let Some(caller) = gateway.gate.caller(token.as_bytes()).await else {
        return (
            StatusCode::UNAUTHORIZED,
            "Supply the hub token in the route or as a Bearer token.",
        )
            .into_response();
    };
    let thread = match caller {
        McpCaller::Thread { id, .. } => Some(id.0),
        McpCaller::Outside => None,
    };
    let mut parts = target.splitn(3, '/');
    let service = parts.next().unwrap_or_default();
    let authority = parts.next().unwrap_or_default();
    if !is_valid_name(service) || !valid_authority(authority) {
        return (
            StatusCode::BAD_REQUEST,
            "Use a service name and host from fronde services ls.",
        )
            .into_response();
    }
    let route = if bearer.is_some() {
        format!("/s/{service}/{authority}")
    } else {
        format!("/s/{token}/{service}/{authority}")
    };
    let mut path = format!("/{}", parts.next().unwrap_or_default());
    if let Some(query) = request.uri().query() {
        path.push('?');
        path.push_str(query);
    }
    let target = Target {
        service,
        authority,
        path,
    };
    let capture =
        if matches!(*request.method(), Method::GET | Method::HEAD) {
            None
        } else {
            let id = journal::start(
                &gateway.database,
                thread,
                service,
                request.method().as_str(),
                authority,
                &target.path,
            )
            .await;
            match id {
                Ok(id) => Some(WriteJournal {
                    database: gateway.database.clone(),
                    id,
                    request: Arc::new(Mutex::new(Capture::default())),
                }),
                Err(_) => return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "The write journal is unavailable. Check the node database before retrying.",
                )
                    .into_response(),
            }
        };
    let (parts, body) = request.into_parts();
    match gateway
        .prepare(target, &parts, thread, capture.is_some())
        .await
    {
        Ok(outbound) => {
            let outbound = stream_request(outbound, body, capture.as_ref());
            match outbound.send().await {
                Ok(response) if response.status() == StatusCode::SWITCHING_PROTOCOLS => {
                    if let Some(capture) = capture {
                        capture
                            .finish(response.status(), UNAVAILABLE.to_owned())
                            .await;
                    }
                    (StatusCode::BAD_GATEWAY, UNAVAILABLE).into_response()
                }
                Ok(response) => relay(response, &route, capture),
                Err(_) => refusal(capture, StatusCode::BAD_GATEWAY, UNAVAILABLE).await,
            }
        }
        Err((status, message)) => {
            if let Some(capture) = &capture {
                capture.read_refused_body(body).await;
            }
            refusal(capture, status, message).await
        }
    }
}

async fn refusal(
    capture: Option<WriteJournal>,
    status: StatusCode,
    message: &'static str,
) -> Response {
    if let Some(capture) = capture {
        capture.finish(status, message.to_owned()).await;
    }
    (status, message).into_response()
}

fn valid_authority(authority: &str) -> bool {
    !authority.contains('@')
        && authority.len() <= 260
        && authority.parse::<axum::http::uri::Authority>().is_ok()
}

impl Gateway {
    async fn prepare(
        &self,
        target: Target<'_>,
        request: &axum::http::request::Parts,
        thread: Option<i64>,
        write: bool,
    ) -> Result<reqwest::RequestBuilder, Refusal> {
        let database_error = (
            StatusCode::SERVICE_UNAVAILABLE,
            "Check the node database before retrying.",
        );
        let settings = services::find(&self.database, target.service)
            .await
            .map_err(|_| database_error)?
            .ok_or((
                StatusCode::NOT_FOUND,
                "Choose a service from fronde services ls.",
            ))?;
        let allowed = services::origin(
            &self.database,
            target.service,
            &target.authority.to_ascii_lowercase(),
        )
        .await
        .map_err(|_| database_error)?
        .ok_or((
            StatusCode::FORBIDDEN,
            "Use a host listed for this service in fronde services ls.",
        ))?;
        if settings.via == "browser" {
            return Err((StatusCode::SERVICE_UNAVAILABLE, BROWSER_REQUIRED));
        }
        if write && settings.policy == "read_only" {
            return Err((
                StatusCode::FORBIDDEN,
                "This service permits GET and HEAD. Use a read method.",
            ));
        }

        let origin =
            Origin::parse(&allowed.origin).map_err(|_| (StatusCode::BAD_GATEWAY, UNAVAILABLE))?;
        let url = Url::parse(&format!("{origin}{}", target.path))
            .map_err(|_| (StatusCode::BAD_REQUEST, "Use a valid path for the service."))?;

        if write {
            use journal::WriteAccess;
            match journal::authorize_write(&self.database, target.service, thread, Utc::now())
                .await
                .map_err(|_| database_error)?
            {
                WriteAccess::Allowed => {}
                WriteAccess::LeaseRequired => return Err((StatusCode::FORBIDDEN, LEASE_HINT)),
                WriteAccess::LeaseExpired => {
                    return Err((StatusCode::FORBIDDEN, EXPIRED_LEASE_HINT));
                }
                WriteAccess::LeaseSpent => return Err((StatusCode::FORBIDDEN, USED_LEASE_HINT)),
                WriteAccess::ReadOnly => {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "This service permits GET and HEAD. Use a read method.",
                    ));
                }
                WriteAccess::Browser => {
                    return Err((StatusCode::SERVICE_UNAVAILABLE, BROWSER_REQUIRED));
                }
                WriteAccess::Missing => {
                    return Err((
                        StatusCode::NOT_FOUND,
                        "Choose a service from fronde services ls.",
                    ));
                }
            }
        }

        let credential_error = (StatusCode::BAD_GATEWAY, UPSTREAM_HINT);
        let credentials = services::credential(&self.database, self.backends.as_ref(), &allowed)
            .await
            .map_err(|_| credential_error)?;
        let credentials = credentials
            .as_ref()
            .map(credential_headers)
            .transpose()
            .map_err(|_| credential_error)?
            .unwrap_or_default();
        let client = direct_client(&origin, !credentials.is_empty())
            .await
            .map_err(|_| (StatusCode::BAD_GATEWAY, UNAVAILABLE))?;

        let mut headers = request.headers.clone();
        strip_hop_headers(&mut headers);
        retain_headers(&mut headers, |name, _| {
            !matches!(
                name.as_str(),
                "host"
                    | "authorization"
                    | "cookie"
                    | "expect"
                    | "forwarded"
                    | "referer"
                    | "origin"
                    | "mcp-session-id"
            ) && !name.as_str().starts_with("x-forwarded-")
        });
        headers.extend(credentials);
        Ok(client.request(request.method.clone(), url).headers(headers))
    }
}

fn stream_request(
    outbound: reqwest::RequestBuilder,
    body: Body,
    journal: Option<&WriteJournal>,
) -> reqwest::RequestBuilder {
    if body.is_end_stream() {
        return outbound;
    }
    let captured = journal.map(|journal| journal.request.clone());
    let body = body.into_data_stream().inspect(move |part| {
        if let (Some(capture), Ok(bytes)) = (&captured, part) {
            capture
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .append(bytes);
        }
    });
    outbound.body(reqwest::Body::wrap_stream(body))
}

fn strip_hop_headers(headers: &mut HeaderMap) {
    let nominated: Vec<HeaderName> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    retain_headers(headers, |name, _| {
        !is_hop_header(name) && !nominated.contains(name)
    });
}

fn retain_headers(headers: &mut HeaderMap, keep: impl Fn(&HeaderName, &HeaderValue) -> bool) {
    let mut retained = HeaderMap::new();
    for (name, value) in &*headers {
        if keep(name, value) {
            retained.append(name.clone(), value.clone());
        }
    }
    *headers = retained;
}

#[derive(Default)]
struct Capture {
    bytes: Vec<u8>,
}

impl Capture {
    fn append(&mut self, bytes: &[u8]) {
        let take = bytes.len().min(journal::BODY_LIMIT - self.bytes.len());
        self.bytes.extend_from_slice(&bytes[..take]);
    }

    fn text(&self) -> String {
        match std::str::from_utf8(&self.bytes) {
            Ok(text) if text.starts_with("base64:") || text.starts_with("text:") => {
                format!("text:{text}")
            }
            Ok(text) => text.to_owned(),
            Err(_) => format!("base64:{}", STANDARD.encode(&self.bytes)),
        }
    }
}

struct WriteJournal {
    database: DatabaseConnection,
    id: i64,
    request: Arc<Mutex<Capture>>,
}

impl WriteJournal {
    async fn read_refused_body(&self, body: Body) {
        // Preserve the request that was refused without waiting for a full upload.
        let mut body = body.into_data_stream();
        let mut captured = Capture::default();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            while let Some(Ok(bytes)) = body.next().await {
                captured.append(&bytes);
                if captured.bytes.len() == journal::BODY_LIMIT {
                    break;
                }
            }
        })
        .await;
        *self
            .request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = captured;
    }

    async fn finish(&self, status: StatusCode, response: String) {
        let request = self
            .request
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .text();
        if journal::finish(&self.database, self.id, status.as_u16(), request, response)
            .await
            .is_err()
        {
            tracing::error!("Cannot finish service journal entry {}", self.id);
        }
    }
}

fn gateway_location(url: &Url, route: &str, location: &HeaderValue) -> Option<HeaderValue> {
    let target = url.join(location.to_str().ok()?).ok()?;
    if target.scheme() != url.scheme() || target.origin() != url.origin() {
        return None;
    }
    let mut rewritten = format!("{route}{}", target.path());
    if let Some(query) = target.query() {
        rewritten.push('?');
        rewritten.push_str(query);
    }
    if let Some(fragment) = target.fragment() {
        rewritten.push('#');
        rewritten.push_str(fragment);
    }
    HeaderValue::from_str(&rewritten).ok()
}

fn relay(upstream: reqwest::Response, route: &str, journal: Option<WriteJournal>) -> Response {
    let status = upstream.status();
    let mut headers = upstream.headers().clone();
    strip_hop_headers(&mut headers);
    let location = headers
        .get(header::LOCATION)
        .and_then(|location| gateway_location(upstream.url(), route, location));
    retain_headers(&mut headers, |name, _| {
        !matches!(
            name.as_str(),
            "set-cookie"
                | "set-cookie2"
                | "authorization"
                | "cookie"
                | "location"
                | "refresh"
                | "clear-site-data"
                | "www-authenticate"
                | "alt-svc"
                | "content-security-policy"
                | "content-security-policy-report-only"
        ) && !name.as_str().starts_with("access-control-")
    });
    if let Some(location) = location {
        headers.insert(header::LOCATION, location);
    }
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        headers.insert(
            "fronde-service-hint",
            HeaderValue::from_static(UPSTREAM_HINT),
        );
    }
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));

    let (send, receive) = mpsc::channel::<Result<Bytes, io::Error>>(1);
    tokio::spawn(async move {
        let mut upstream = upstream.bytes_stream();
        let mut captured = Capture::default();
        loop {
            let next = tokio::select! {
                () = send.closed() => break,
                next = upstream.next() => next,
            };
            match next {
                Some(Ok(bytes)) => {
                    if journal.is_some() {
                        captured.append(&bytes);
                    }
                    if send.send(Ok(bytes)).await.is_err() {
                        break;
                    }
                }
                Some(Err(_)) => {
                    let _ = send
                        .send(Err(io::Error::other(
                            "The service stopped sending its response.",
                        )))
                        .await;
                    break;
                }
                None => break,
            }
        }
        if let Some(journal) = journal {
            journal.finish(status, captured.text()).await;
        }
    });
    let body = Body::from_stream(stream::unfold(receive, |mut receive| async {
        receive.recv().await.map(|item| (item, receive))
    }));
    (status, headers, body).into_response()
}
