//! The HTTP gateway for a service's approved origins.

mod browser;

use crate::browser::{Browser, Cards, Failure, WRITE_OUTCOME_UNKNOWN, imported_header};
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
use browser::BrowserRequest;
use chrono::{DateTime, Utc};
use fronde_db::DatabaseConnection;
use fronde_db::secret_store::{Placed, SecretStore};
use fronde_db::services::{self, journal};
use fronde_hub::Hub;
use fronde_hub::config::is_valid_name;
use fronde_hub::mcp::McpCaller;
use fronde_hub::origin::Origin;
use fronde_hub::services::{credential_headers, direct_client, is_hop_header};
use fronde_protocol::ThreadId;
use futures::{StreamExt as _, stream};
use http_body::Body as _;
use reqwest::Url;
use std::io;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

struct Gateway {
    database: DatabaseConnection,
    secrets: Option<Arc<SecretStore>>,
    gate: Arc<Gate>,
    browser: Arc<Browser>,
    cards: Cards,
}

pub(super) fn router(hub: &Hub, gate: Arc<Gate>, browser: Arc<Browser>) -> Router {
    Router::new()
        .route("/s/{*target}", any(handle))
        .with_state(Arc::new(Gateway {
            database: hub.db.clone(),
            secrets: hub.secrets.clone(),
            gate,
            browser,
            cards: Cards::new(hub),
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

enum PreparationFailure {
    Refused(Refusal),
    /// A refusal that names the service and what to run.
    Credentials(String),
    Browser(Failure),
}

impl From<Refusal> for PreparationFailure {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

const COOKIE_FALLBACK_HINT: &str = "Open the paired browser to send requests with an Authorization header or a browser placeholder.";
const EXPORT_COOKIES_HINT: &str = "Export the service cookies again.";

/// Why a credential is not there any more.
enum Ended {
    Expired(DateTime<Utc>),
    /// It was held in memory only, and Fronde restarted.
    Lost,
}

impl Ended {
    fn what_happened(&self) -> String {
        match self {
            Self::Expired(at) => format!("expired on {}", at.format("%Y-%m-%d %H:%M:%S UTC")),
            Self::Lost => "is gone: Fronde kept it in memory only and restarted".to_owned(),
        }
    }

    fn headers(&self, service: &str, origin: &str) -> String {
        format!(
            "The credential of the service {service} for {origin} {}. Run `fronde services add {service} --origin {origin}` to ask the owner for it again. Add the --credential and --header options of the first setup.",
            self.what_happened()
        )
    }

    fn cookies(&self, service: &str, origin: &str) -> String {
        format!(
            "The paired browser is not connected, and the cookie export of the service {service} for {origin} {}. Ask the owner to open the paired browser, then send the request again. To work while the browser is closed, run `fronde services export-cookies {service}`.",
            self.what_happened()
        )
    }
}

enum Outbound {
    Direct {
        request: reqwest::RequestBuilder,
        cookie_fallback: bool,
    },
    Browser(BrowserRequest),
}

struct Target<'a> {
    service: &'a str,
    authority: &'a str,
    path: String,
}

async fn handle(State(gateway): State<Arc<Gateway>>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    let path = path.strip_prefix("/s/").unwrap_or_default();
    let mut bearer_caller = None;
    if let Some(token) = bearer(request.headers()) {
        bearer_caller = gateway.gate.caller(token.as_bytes()).await;
    }
    let bearer_authenticated = bearer_caller.is_some();
    let (path_token, target) = if bearer_authenticated {
        ("", path)
    } else {
        path.split_once('/').unwrap_or((path, ""))
    };
    let caller = match bearer_caller {
        Some(caller) => Some(caller),
        None => gateway.gate.caller(path_token.as_bytes()).await,
    };
    let Some(caller) = caller else {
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
    let route = if bearer_authenticated {
        format!("/s/{service}")
    } else {
        format!("/s/{path_token}/{service}")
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
        .prepare(
            target,
            &parts,
            thread,
            capture.is_some(),
            bearer_authenticated,
        )
        .await
    {
        Ok(Outbound::Direct {
            request,
            cookie_fallback,
        }) => {
            let outbound = if cookie_fallback {
                let bytes = match BrowserRequest::upload(body, capture.as_ref()).await {
                    Ok(bytes) => bytes,
                    Err((status, message)) => return refusal(capture, status, message).await,
                };
                if contains_placeholder(&bytes) {
                    return refusal(
                        capture,
                        StatusCode::SERVICE_UNAVAILABLE,
                        COOKIE_FALLBACK_HINT,
                    )
                    .await;
                }
                if capture.is_some()
                    && let Err((status, message)) = gateway.authorize(service, thread, true).await
                {
                    return refusal(capture, status, message).await;
                }
                request.body(bytes)
            } else {
                stream_request(request, body, capture.as_ref())
            };
            let failure_hint = if capture.is_some() {
                WRITE_OUTCOME_UNKNOWN
            } else {
                UNAVAILABLE
            };
            match outbound.send().await {
                Ok(response) if response.status() == StatusCode::SWITCHING_PROTOCOLS => {
                    if let Some(capture) = capture {
                        capture
                            .finish(response.status(), failure_hint.to_owned())
                            .await;
                    }
                    (StatusCode::BAD_GATEWAY, failure_hint).into_response()
                }
                Ok(response) => relay(
                    response,
                    &format!("{route}/{authority}"),
                    capture,
                    cookie_fallback,
                ),
                Err(_) => refusal(capture, StatusCode::BAD_GATEWAY, failure_hint).await,
            }
        }
        Ok(Outbound::Browser(outbound)) => {
            if capture.is_some()
                && let Err((status, message)) = gateway.authorize(service, thread, false).await
            {
                if let Some(capture) = &capture {
                    capture.read_refused_body(body).await;
                }
                return refusal(capture, status, message).await;
            }
            let bytes = match BrowserRequest::upload(body, capture.as_ref()).await {
                Ok(bytes) => bytes,
                Err((status, message)) => return refusal(capture, status, message).await,
            };
            if let Err(error) = outbound.permission().await {
                if matches!(error, Failure::Disconnected) {
                    gateway
                        .cards
                        .disconnected(thread.map(ThreadId), service, false)
                        .await;
                }
                return refusal(capture, browser::refusal_status(&error), error.hint()).await;
            }
            if capture.is_some()
                && let Err((status, message)) = gateway.authorize(service, thread, true).await
            {
                return refusal(capture, status, message).await;
            }
            match outbound.fetch(bytes, &route).await {
                Ok((status, headers, bytes)) => {
                    browser::reply(status, headers, bytes, capture).await
                }
                Err(error) => {
                    let unknown = matches!(
                        &error,
                        Failure::WriteOutcomeUnknown(cause) if matches!(**cause, Failure::Disconnected)
                    );
                    if unknown || matches!(error, Failure::Disconnected) {
                        gateway
                            .cards
                            .disconnected(thread.map(ThreadId), service, unknown)
                            .await;
                    }
                    refusal(capture, browser::refusal_status(&error), error.hint()).await
                }
            }
        }
        Err(error) => {
            if let Some(capture) = &capture {
                capture.read_refused_body(body).await;
            }
            match error {
                PreparationFailure::Refused((status, message)) => {
                    refusal(capture, status, message).await
                }
                PreparationFailure::Credentials(message) => {
                    refusal(capture, StatusCode::BAD_GATEWAY, message).await
                }
                PreparationFailure::Browser(error) => {
                    refusal(capture, browser::refusal_status(&error), error.hint()).await
                }
            }
        }
    }
}

async fn refusal(
    capture: Option<WriteJournal>,
    status: StatusCode,
    message: impl Into<String>,
) -> Response {
    let message = message.into();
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
        bearer_authenticated: bool,
    ) -> Result<Outbound, PreparationFailure> {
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
        if write && settings.policy == "read_only" {
            return Err((
                StatusCode::FORBIDDEN,
                "This service permits GET and HEAD. Use a read method.",
            )
                .into());
        }

        let origin =
            Origin::parse(&allowed.origin).map_err(|_| (StatusCode::BAD_GATEWAY, UNAVAILABLE))?;
        let url = Url::parse(&format!("{origin}{}", target.path))
            .map_err(|_| (StatusCode::BAD_REQUEST, "Use a valid path for the service."))?;

        let mut headers = request.headers.clone();
        strip_hop_headers(&mut headers);
        let device = headers.remove("fronde-browser-device");
        retain_headers(&mut headers, |name, _| {
            name.as_str() != "mcp-session-id"
                && name.as_str() != "forwarded"
                && !name.as_str().starts_with("x-forwarded-")
        });
        let mut fallback = None;
        if settings.via == "browser" {
            let device = device
                .as_ref()
                .map(HeaderValue::to_str)
                .transpose()
                .map_err(|_| {
                    (
                        StatusCode::BAD_REQUEST,
                        "Use a device identifier from the browser settings page.",
                    )
                })?;
            match self.browser.connection(device).await {
                Ok(connection) => {
                    // A route token leaves Authorization available for a browser placeholder.
                    if bearer_authenticated {
                        headers.remove(header::AUTHORIZATION);
                    }
                    headers.remove(header::COOKIE);
                    return Ok(Outbound::Browser(BrowserRequest {
                        connection,
                        database: self.database.clone(),
                        service: target.service.to_owned(),
                        method: request.method.clone(),
                        url,
                        headers,
                    }));
                }
                Err(error @ (Failure::Disconnected | Failure::NoPairedDevice)) => {
                    // An explicit choice of device must not silently change transport.
                    let mut ended = None;
                    if device.is_none() {
                        let imported = imported_header(
                            &self.database,
                            self.secrets.as_deref(),
                            &allowed,
                            &url,
                        )
                        .await
                        .map_err(|_| (StatusCode::BAD_GATEWAY, EXPORT_COOKIES_HINT))?;
                        match imported {
                            Placed::Kept(cookie) => fallback = Some(cookie),
                            Placed::Absent => {}
                            Placed::Expired(at) => ended = Some(Ended::Expired(at)),
                            Placed::Lost => ended = Some(Ended::Lost),
                        }
                    }
                    if fallback.is_none() {
                        if matches!(error, Failure::Disconnected) {
                            self.cards
                                .disconnected(thread.map(ThreadId), target.service, false)
                                .await;
                        }
                        return Err(match ended {
                            Some(ended) => PreparationFailure::Credentials(
                                ended.cookies(target.service, &allowed.origin),
                            ),
                            None => PreparationFailure::Browser(error),
                        });
                    }
                }
                Err(error) => return Err(PreparationFailure::Browser(error)),
            }
        }
        let cookie_fallback = fallback.is_some();
        if cookie_fallback
            && ((!bearer_authenticated && headers.contains_key(header::AUTHORIZATION))
                || contains_placeholder(target.path.as_bytes())
                || headers
                    .values()
                    .any(|value| contains_placeholder(value.as_bytes())))
        {
            return Err((StatusCode::SERVICE_UNAVAILABLE, COOKIE_FALLBACK_HINT).into());
        }
        let credential_error = (StatusCode::BAD_GATEWAY, UPSTREAM_HINT);
        let credentials = if let Some(cookie) = fallback {
            let mut headers = HeaderMap::new();
            headers.insert(header::COOKIE, cookie);
            headers
        } else {
            let ended = |ended: Ended| {
                PreparationFailure::Credentials(ended.headers(target.service, &allowed.origin))
            };
            match services::credential(&self.database, self.secrets.as_deref(), &allowed)
                .await
                .map_err(|_| credential_error)?
            {
                Placed::Kept(secret) => {
                    credential_headers(&secret).map_err(|_| credential_error)?
                }
                Placed::Absent => HeaderMap::new(),
                Placed::Expired(at) => return Err(ended(Ended::Expired(at))),
                Placed::Lost => return Err(ended(Ended::Lost)),
            }
        };
        // Spent only once there is something to send the write with.
        if write && !cookie_fallback {
            self.authorize(target.service, thread, true).await?;
        }
        let client = direct_client(&origin, !credentials.is_empty())
            .await
            .map_err(|_| (StatusCode::BAD_GATEWAY, UNAVAILABLE))?;

        retain_headers(&mut headers, |name, _| {
            !matches!(
                name.as_str(),
                "host" | "authorization" | "cookie" | "expect" | "referer" | "origin"
            )
        });
        headers.extend(credentials);
        Ok(Outbound::Direct {
            request: client.request(request.method.clone(), url).headers(headers),
            cookie_fallback,
        })
    }

    async fn authorize(
        &self,
        service: &str,
        thread: Option<i64>,
        spend: bool,
    ) -> Result<(), Refusal> {
        use journal::WriteAccess;
        let now = Utc::now();
        let access = if spend {
            journal::authorize_write(&self.database, service, thread, now).await
        } else {
            journal::check_write(&self.database, service, thread, now).await
        };
        match access.map_err(|_| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "Check the node database before retrying.",
            )
        })? {
            WriteAccess::Allowed => Ok(()),
            WriteAccess::LeaseRequired => Err((StatusCode::FORBIDDEN, LEASE_HINT)),
            WriteAccess::LeaseExpired => Err((StatusCode::FORBIDDEN, EXPIRED_LEASE_HINT)),
            WriteAccess::LeaseSpent => Err((StatusCode::FORBIDDEN, USED_LEASE_HINT)),
            WriteAccess::ReadOnly => Err((
                StatusCode::FORBIDDEN,
                "This service permits GET and HEAD. Use a read method.",
            )),
            WriteAccess::Missing => Err((
                StatusCode::NOT_FOUND,
                "Choose a service from fronde services ls.",
            )),
        }
    }
}

fn contains_placeholder(bytes: &[u8]) -> bool {
    [
        b"{{fronde:".as_slice(),
        b"{{fronde%3a",
        b"%7b%7bfronde:",
        b"%7b%7bfronde%3a",
    ]
    .into_iter()
    .any(|prefix| {
        bytes
            .windows(prefix.len())
            .any(|part| part.eq_ignore_ascii_case(prefix))
    })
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

fn response_headers(
    status: StatusCode,
    mut headers: HeaderMap,
    url: &Url,
    route: &str,
) -> HeaderMap {
    strip_hop_headers(&mut headers);
    let location = headers
        .get(header::LOCATION)
        .and_then(|location| gateway_location(url, route, location));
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

    headers
}

fn relay(
    upstream: reqwest::Response,
    route: &str,
    journal: Option<WriteJournal>,
    cookie_fallback: bool,
) -> Response {
    let status = upstream.status();
    let mut headers = response_headers(status, upstream.headers().clone(), upstream.url(), route);
    if cookie_fallback && status == StatusCode::UNAUTHORIZED {
        headers.insert(
            "fronde-service-hint",
            HeaderValue::from_static(EXPORT_COOKIES_HINT),
        );
    }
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
