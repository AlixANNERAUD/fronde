//! The signed-in owner can upload, download and discard chat files over HTTP. The routes are
//! under `/ws` so that a central or a paired node can relay them like the chat.

use crate::web::{Web, same_origin};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use fronde_agent::attachments::{DiscardUpload, UploadError};
use fronde_protocol::INLINE_IMAGE_TYPES;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use std::io::ErrorKind;
use std::sync::Arc;
use tokio_util::io::ReaderStream;

/// A file is data: a browser that opens one runs nothing it holds and loads nothing for it.
const NOTHING: HeaderValue = HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'");

pub(crate) fn routes() -> Router<Arc<Web>> {
    Router::new()
        .route("/ws/attachments", post(upload))
        .route("/ws/attachments/{id}", get(download).delete(discard))
}

#[derive(Deserialize)]
struct Named {
    /// The name the file had.
    #[serde(default)]
    name: String,
}

/// The body is the file's bytes, written to disk as they come.
async fn upload(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Query(Named { name }): Query<Named>,
    body: Body,
) -> Response {
    if !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !web.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|size| size > web.attachment_size) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let kept = web
        .threads
        .attachments()
        .upload(
            &web.owner,
            &name,
            web.attachment_size,
            body.into_data_stream(),
        )
        .await;
    match kept {
        Ok(file) => (
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(file),
        )
            .into_response(),
        Err(UploadError::TooLarge) => StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(UploadError::Idle) => StatusCode::REQUEST_TIMEOUT.into_response(),
        Err(UploadError::InProgress) => (
            StatusCode::TOO_MANY_REQUESTS,
            "Trop de téléversements en cours. Attends que l’un se termine, puis réessaie.",
        )
            .into_response(),
        Err(UploadError::PendingLimit) => (
            StatusCode::TOO_MANY_REQUESTS,
            "Trop de fichiers en attente. Envoie ou retire les fichiers déjà ajoutés. Ceux d’une page rechargée comptent jusqu’à leur expiration, au plus 24 heures.",
        )
            .into_response(),
        Err(UploadError::Failed(error)) => {
            tracing::warn!("an upload was not kept: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn discard(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> StatusCode {
    if !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN;
    }
    if !web.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED;
    }
    match web.threads.attachments().discard(&web.owner, &id).await {
        Ok(DiscardUpload::Deleted) => StatusCode::NO_CONTENT,
        Ok(DiscardUpload::Missing) => StatusCode::NOT_FOUND,
        Ok(DiscardUpload::Sent) => StatusCode::CONFLICT,
        Err(error) => {
            tracing::warn!("cannot discard an upload: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

/// The four image types show in the page; any other file is a download, whatever it holds.
async fn download(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !web.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let (file, path) = match web.threads.attachments().get(&id).await {
        Ok(Some(found)) => found,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!("cannot read an attachment: {error:#}");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let bytes = match tokio::fs::File::open(&path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return StatusCode::NOT_FOUND.into_response();
        }
        Err(error) => {
            tracing::error!("cannot open {}: {error}", path.display());
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let image = INLINE_IMAGE_TYPES
        .iter()
        .find(|media_type| **media_type == file.media_type);
    let (media_type, shown) = match image {
        Some(media_type) => (*media_type, "inline"),
        None => ("application/octet-stream", "attachment"),
    };
    (
        file_headers(
            media_type,
            shown,
            &file.name,
            file.size,
            "private, max-age=86400",
        ),
        Body::from_stream(ReaderStream::new(bytes)),
    )
        .into_response()
}

/// The headers of a file's bytes: `shown` is `inline` or `attachment`.
pub(crate) fn file_headers(
    media_type: &'static str,
    shown: &str,
    name: &str,
    size: u64,
    cache: &'static str,
) -> [(HeaderName, HeaderValue); 6] {
    let disposition = format!(
        "{shown}; filename*=UTF-8''{}",
        utf8_percent_encode(name, NON_ALPHANUMERIC)
    );
    let disposition = HeaderValue::from_str(&disposition).expect("a percent-encoded name is ASCII");
    [
        (header::CONTENT_TYPE, HeaderValue::from_static(media_type)),
        (header::CONTENT_LENGTH, HeaderValue::from(size)),
        (header::CONTENT_DISPOSITION, disposition),
        (header::CONTENT_SECURITY_POLICY, NOTHING),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
    ]
}
