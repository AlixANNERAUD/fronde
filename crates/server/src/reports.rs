//! Markdown reports published by an active thread and read by the signed-in owner.

use anyhow::{Context as _, Result};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use fronde_agent::log::Report;
use fronde_agent::threads::Threads;
use fronde_db::{DatabaseConnection, kv};
use fronde_hub::mcp::McpCaller;
use fronde_protocol::{Event, ThreadId, check_title};
use serde::Deserialize;
use std::path::{Path as FilePath, PathBuf};
use std::sync::Arc;

pub const MAX_MARKDOWN: usize = 1024 * 1024;

#[derive(Clone)]
pub struct Reports {
    directory: PathBuf,
    database: DatabaseConnection,
    threads: Arc<Threads>,
}

#[derive(Deserialize)]
struct Publication {
    title: String,
    markdown: String,
}

impl Reports {
    pub fn new(directory: &FilePath, database: DatabaseConnection, threads: Arc<Threads>) -> Self {
        Self {
            directory: directory.join("reports"),
            database,
            threads,
        }
    }

    pub fn publish_route(&self) -> Router {
        Router::new()
            .route("/auth/reports/publish", post(publish))
            .layer(DefaultBodyLimit::max(6 * MAX_MARKDOWN + 1024))
            .with_state(self.clone())
    }

    pub fn read_routes(&self) -> Router {
        Router::new()
            .route("/auth/reports", get(catalogue))
            .route("/auth/reports/{id}", get(read))
            .with_state(self.clone())
    }

    async fn publish(&self, thread: ThreadId, title: String, markdown: String) -> Result<String> {
        let thread = self
            .threads
            .assistant(thread)
            .await?
            .context("thread ended")?;
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes)
            .map_err(|error| anyhow::anyhow!("cannot make a report identifier: {error}"))?;
        let id = crate::web::hex(&bytes);
        let directory = self.directory.clone();
        let file = directory.join(format!("{id}.md"));
        tokio::task::spawn_blocking(move || {
            fronde_fs::create_dir_all(&directory)?;
            fronde_fs::write_atomic(file, markdown)
        })
        .await??;

        thread
            .log()
            .append(Event::Report {
                id: id.clone(),
                title,
            })
            .await?;
        Ok(id)
    }
}

async fn publish(
    State(reports): State<Reports>,
    Extension(caller): Extension<McpCaller>,
    Json(publication): Json<Publication>,
) -> Response {
    let McpCaller::Thread {
        id, turn: Some(_), ..
    } = caller
    else {
        return (
            StatusCode::FORBIDDEN,
            "Run fronde report during a turn in its conversation.",
        )
            .into_response();
    };
    let title = match check_title(&publication.title) {
        Ok(title) => title,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                "Give the report a title of 1 to 80 visible characters on one line.",
            )
                .into_response();
        }
    };
    if publication.markdown.len() > MAX_MARKDOWN || publication.markdown.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            "Give a non-empty Markdown file of at most 1 MiB.",
        )
            .into_response();
    }
    match reports.publish(id, title, publication.markdown).await {
        Ok(id) => (StatusCode::CREATED, format!("/documents/{id}")).into_response(),
        Err(error) => failed(
            error,
            "Check that the node can write its reports directory and database.",
        ),
    }
}

async fn catalogue(State(reports): State<Reports>) -> Response {
    let listed = async {
        let mut entries = kv::values(&reports.database, "reports")
            .await?
            .into_iter()
            .map(|value| serde_json::from_slice::<Report>(&value))
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_unstable_by_key(|report| std::cmp::Reverse(report.at));
        Ok(entries)
    }
    .await;
    match listed {
        Ok(entries) => ([(header::CACHE_CONTROL, "no-store")], Json(entries)).into_response(),
        Err(error) => failed(error, "Impossible de charger les documents."),
    }
}

async fn read(State(reports): State<Reports>, Path(id): Path<String>) -> Response {
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let value = async {
        let Some(value) = kv::get(&reports.database, "reports", &id).await? else {
            return Ok(None);
        };
        let report = serde_json::from_slice::<Report>(&value)?;
        let markdown =
            tokio::fs::read_to_string(reports.directory.join(format!("{id}.md"))).await?;
        Ok(Some(
            serde_json::json!({ "report": report, "markdown": markdown }),
        ))
    }
    .await;
    match value {
        Ok(Some(document)) => {
            ([(header::CACHE_CONTROL, "no-store")], Json(document)).into_response()
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed(error, "Impossible de charger le document."),
    }
}

fn failed(error: anyhow::Error, message: &'static str) -> Response {
    tracing::error!("report request failed: {error:#}");
    (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
}
