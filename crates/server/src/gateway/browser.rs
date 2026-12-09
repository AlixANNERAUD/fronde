use super::{Capture, Refusal, WriteJournal, response_headers};
use crate::browser::{BODY_LIMIT, Connection, Failure};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fronde_hub::origin::Origin;
use futures::StreamExt as _;
use reqwest::Url;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(super) struct BrowserRequest {
    pub connection: Arc<Connection>,
    pub service: String,
    pub method: Method,
    pub url: Url,
    pub headers: HeaderMap,
    pub database: fronde_db::DatabaseConnection,
}

#[derive(Deserialize)]
struct FetchResult {
    status: u16,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
    truncated: bool,
}

impl BrowserRequest {
    pub(super) async fn upload(
        body: Body,
        journal: Option<&WriteJournal>,
    ) -> Result<Bytes, Refusal> {
        let mut bytes = Vec::new();
        let mut stream = body.into_data_stream();
        while let Some(part) = stream.next().await {
            let part = part.map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "Send the complete request body again.",
                )
            })?;
            if let Some(journal) = journal {
                journal
                    .request
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .append(&part);
            }
            if bytes.len() + part.len() > BODY_LIMIT {
                return Err((
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "Send a browser request body of at most 8 MiB.",
                ));
            }
            bytes.extend_from_slice(&part);
        }
        Ok(bytes.into())
    }

    pub(super) async fn fetch(
        &self,
        bytes: Bytes,
        route: &str,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), Failure> {
        let dispatched = Arc::new(AtomicBool::new(false));
        let read = matches!(self.method, Method::GET | Method::HEAD);
        let result = self
            .fetch_once(bytes.clone(), route, dispatched.clone())
            .await;
        if let Err(Failure::OriginNotPermitted(Some(origin))) = &result
            && read
        {
            self.connection
                .permission(&self.service, &origin.to_string())
                .await?;
            return self.fetch_once(bytes, route, dispatched).await;
        }
        result.map_err(|error| {
            let refused_before_fetch = matches!(
                &error,
                Failure::Rejected { code, .. }
                    if matches!(code.as_str(), "unknown_placeholder" | "invalid_request")
            );
            if !read && !refused_before_fetch && dispatched.load(Ordering::Relaxed) {
                Failure::WriteOutcomeUnknown(Box::new(error))
            } else {
                error
            }
        })
    }

    async fn fetch_once(
        &self,
        bytes: Bytes,
        route: &str,
        dispatched: Arc<AtomicBool>,
    ) -> Result<(StatusCode, HeaderMap, Vec<u8>), Failure> {
        let headers: Result<Vec<_>, _> = self
            .headers
            .iter()
            .map(|(name, value)| value.to_str().map(|value| (name.as_str(), value)))
            .collect();
        let headers = headers.map_err(|_| Failure::Invalid)?;
        let result = self
            .connection
            .call_tracked(
                json!({
                    "type": "fetch",
                    "method": self.method.as_str(),
                    "service": self.service,
                    "url": self.url.as_str(),
                    "headers": headers,
                    "body": (!bytes.is_empty()).then(|| STANDARD.encode(&bytes)),
                    "max_response_bytes": BODY_LIMIT,
                    "timeout_ms": 60_000,
                }),
                Duration::from_secs(65),
                dispatched,
            )
            .await;
        let result = match result {
            Err(Failure::OriginNotPermitted(Some(origin))) if !self.allows(&origin).await? => {
                return Err(Failure::RedirectOutsideService(origin));
            }
            result => result?,
        };
        let result: FetchResult = serde_json::from_value(result).map_err(|_| Failure::Invalid)?;
        let status = StatusCode::from_u16(result.status).map_err(|_| Failure::Invalid)?;
        if status.is_informational() {
            return Err(Failure::Invalid);
        }
        let final_url = Url::parse(&result.url).map_err(|_| Failure::Invalid)?;
        let origin = Origin::of_url(&final_url).map_err(|_| Failure::Invalid)?;
        if !self.allows(&origin).await? {
            return Err(Failure::RedirectOutsideService(origin));
        }
        let bytes = STANDARD.decode(result.body).map_err(|_| Failure::Invalid)?;
        if bytes.len() > BODY_LIMIT {
            return Err(Failure::TooLarge);
        }
        let mut headers = HeaderMap::new();
        for (name, value) in result.headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| Failure::Invalid)?;
            let value = HeaderValue::from_str(&value).map_err(|_| Failure::Invalid)?;
            if !matches!(
                name.as_str(),
                "content-encoding" | "content-length" | "transfer-encoding"
            ) {
                headers.append(name, value);
            }
        }
        let route = format!("{route}/{}", origin.authority());
        let mut headers = response_headers(status, headers, &final_url, &route);
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            headers.insert(
                "fronde-service-hint",
                HeaderValue::from_static("Run fronde services connect to sign in again."),
            );
        }
        if result.truncated {
            headers.insert(
                "fronde-response-truncated",
                HeaderValue::from_static("true"),
            );
        }
        Ok((status, headers, bytes))
    }

    pub(super) async fn permission(&self) -> Result<(), Failure> {
        self.connection
            .permission(&self.service, &self.url.origin().ascii_serialization())
            .await
    }

    async fn allows(&self, origin: &Origin) -> Result<bool, Failure> {
        fronde_db::services::origin(&self.database, &self.service, &origin.authority())
            .await
            .map(|allowed| allowed.is_some_and(|allowed| allowed.origin == origin.to_string()))
            .map_err(|_| Failure::Invalid)
    }
}

pub(super) async fn reply(
    status: StatusCode,
    headers: HeaderMap,
    bytes: Vec<u8>,
    journal: Option<WriteJournal>,
) -> Response {
    if let Some(journal) = journal {
        let mut capture = Capture::default();
        capture.append(&bytes);
        journal.finish(status, capture.text()).await;
    }
    (status, headers, bytes).into_response()
}

pub(super) fn refusal_status(error: &Failure) -> StatusCode {
    match error {
        Failure::WriteOutcomeUnknown(error) => refusal_status(error),
        Failure::Disconnected
        | Failure::NoPairedDevice
        | Failure::Ambiguous(_)
        | Failure::DeviceLookup => StatusCode::SERVICE_UNAVAILABLE,
        Failure::Timeout => StatusCode::GATEWAY_TIMEOUT,
        Failure::OriginNotPermitted(_) => StatusCode::FORBIDDEN,
        Failure::Rejected { code, .. } if code == "declined" => StatusCode::FORBIDDEN,
        Failure::Rejected { code, .. } if code == "timeout" => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::BAD_GATEWAY,
    }
}
