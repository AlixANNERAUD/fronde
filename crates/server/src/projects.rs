//! Local Git projects. Only the owner's terminal makes or forgets bindings. Neither the chat
//! nor an agent supplies a repository path, and the chat never sees the owner's remote URL.

use crate::web::{Web, same_origin};
use anyhow::{Context as _, ensure};
use axum::extract::{Path as Param, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use fronde_agent::threads::ThreadId;
use fronde_db::{DatabaseConnection, kv};
use fronde_hub::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;

mod cli;
pub(crate) mod git;
pub(crate) use cli::{Action, run};

const PROJECTS: &str = "git-projects";
const TASKS: &str = "git-tasks";

/// Creation runs offline, so the settings may have changed before the node starts. Guard
/// the whole chat, not just project metadata: agents and the file viewer share the worktree.
pub(crate) async fn check_access(config: &Config, db: &DatabaseConnection) -> anyhow::Result<()> {
    let Some(web) = &config.web else {
        // A hub without chat serves neither threads nor their files.
        return Ok(());
    };
    if cfg!(target_os = "linux") && config.agent.sandbox && web.password.is_some() {
        return Ok(());
    }
    ensure!(
        kv::values(db, TASKS).await?.is_empty(),
        "Git tasks require the Linux agent sandbox and a [web] password; enable both or detach the tasks listed by `fronde project tasks`"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Project {
    name: String,
    root: PathBuf,
    github: Option<String>,
    git_dev: u64,
    git_ino: u64,
}

impl Project {
    async fn load(db: &DatabaseConnection, name: &str) -> anyhow::Result<Self> {
        let value = kv::get(db, PROJECTS, name)
            .await?
            .context("unknown project; see project list")?;
        Ok(serde_json::from_slice(&value)?)
    }

    fn check(&self) -> anyhow::Result<()> {
        ensure!(
            self.root.canonicalize()? == self.root
                && git::identity(&self.root.join(".git"))? == (self.git_dev, self.git_ino),
            "the project moved or changed; restore the registered checkout"
        );
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Task {
    thread: ThreadId,
    project: String,
    base: String,
    base_commit: String,
    branch: String,
    github: Option<String>,
    checkout_dev: u64,
    checkout_ino: u64,
}

impl Task {
    async fn load(db: &DatabaseConnection, thread: ThreadId) -> anyhow::Result<Option<Self>> {
        let Some(value) = kv::get(db, TASKS, &thread.to_string()).await? else {
            return Ok(None);
        };
        let task: Task = serde_json::from_slice(&value)?;
        ensure!(task.thread == thread, "inconsistent Git task binding");
        Ok(Some(task))
    }
}

/// A reader can inspect history from the primary repository and verify the identity of the
/// agent's checkout through an open directory descriptor. Neither comes from its `.git` file.
pub(crate) struct Repository {
    pub root: PathBuf,
    pub branch: String,
    pub base_commit: String,
    pub checkout_dev: u64,
    pub checkout_ino: u64,
}

pub(crate) async fn repository(
    db: &DatabaseConnection,
    thread: ThreadId,
) -> anyhow::Result<Option<Repository>> {
    let Some(task) = Task::load(db, thread).await? else {
        return Ok(None);
    };
    let project = Project::load(db, &task.project).await?;
    project.check()?;
    Ok(Some(Repository {
        root: project.root,
        branch: task.branch,
        base_commit: task.base_commit,
        checkout_dev: task.checkout_dev,
        checkout_ino: task.checkout_ino,
    }))
}

pub(crate) fn routes() -> Router<Arc<Web>> {
    Router::new().route("/ws/projects/{thread}", get(show))
}

async fn show(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Param(thread): Param<i64>,
) -> Response {
    if headers.contains_key(header::ORIGIN) && !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if (!web.relayed && web.sign_in.is_none()) || !web.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match Task::load(&web.database, ThreadId(thread)).await {
        Ok(Some(task)) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "project": task.project, "branch": task.branch, "base": task.base,
                "base_commit": task.base_commit, "github": task.github
            })),
        )
            .into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
