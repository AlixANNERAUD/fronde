//! The saved observation belongs to the thread's own stream. Do not follow the working folder
//! of a review or retry back to the original thread when looking up a comparison.

use super::{Web, target};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fronde_agent::threads::ThreadId;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

async fn owner(web: &Web, headers: &HeaderMap, thread: i64) -> Result<ThreadId, StatusCode> {
    // Loopback access alone is not a sign-in. Only the router on an outbound link is relayed:
    // the central checked the owner of the selected node, or the accepting node checked the
    // paired origin's session, opened from its own authenticated page.
    if !web.relayed && web.sign_in.is_none() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    target(web, headers, thread, "").await?;
    Ok(ThreadId(thread))
}

#[derive(Deserialize)]
pub(super) struct Stream {
    #[serde(default)]
    log_id: String,
}

fn show(value: Option<impl Serialize>) -> Response {
    let response = match value {
        Some(value) => Json(value).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    };
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        response,
    )
        .into_response()
}

pub(super) async fn list(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path(thread): Path<i64>,
    Query(Stream { log_id }): Query<Stream>,
) -> Result<Response, StatusCode> {
    let thread = owner(&web, &headers, thread).await?;
    let history = web
        .threads
        .change_history(thread, &log_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(show(history))
}

pub(super) async fn turn(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Path((thread, seq)): Path<(i64, u64)>,
    Query(Stream { log_id }): Query<Stream>,
) -> Result<Response, StatusCode> {
    let thread = owner(&web, &headers, thread).await?;
    let turn = web
        .threads
        .turn_changes(thread, &log_id, seq)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(show(turn))
}
