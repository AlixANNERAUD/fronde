//! What changed while one prompt was running. The worktree can be dirty before the prompt and
//! another writer may change it too: these are observations, never claims about the author.
//! A turn's own log id and starting entry identify its saved comparison, even after a restart.

use super::{ThreadId, Threads};
#[cfg(target_os = "linux")]
use fronde_db::DatabaseConnection;
use fronde_db::kv;
use fronde_entity::streams;
use fronde_protocol::changes::{ChangeHistory, ChangeSummary, TurnChanges};
use sea_orm::{ConnectionTrait, EntityTrait};
use serde::Deserialize;

#[cfg(target_os = "linux")]
mod patch;
#[cfg(target_os = "linux")]
mod snapshot;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
use fronde_protocol::changes::ChangeKind;
#[cfg(target_os = "linux")]
use patch::*;

/// How many comparisons a thread keeps, most recent first.
#[cfg(target_os = "linux")]
const KEEP: usize = 20;

/// Only the provisioner's binding in the database is authoritative. Never follow the checkout's
/// own '.git' pointer to find its repository.
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
struct Binding {
    thread: ThreadId,
    checkout_dev: u64,
    checkout_ino: u64,
}

async fn binding(db: &impl ConnectionTrait, thread: ThreadId) -> anyhow::Result<Option<Binding>> {
    let Some(bytes) = kv::get(db, "git-tasks", &thread.to_string()).await? else {
        return Ok(None);
    };
    let binding: Binding = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(binding.thread == thread);
    Ok(Some(binding))
}

fn scope(thread: ThreadId, log_id: &str) -> String {
    format!("turn-changes:{thread}:{log_id}")
}

async fn index(db: &impl ConnectionTrait, scope: &str) -> anyhow::Result<Vec<ChangeSummary>> {
    match kv::get(db, scope, "index").await? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(Vec::new()),
    }
}

enum ReviewScope {
    Ordinary,
    Project(String),
}

impl Threads {
    /// A relay may route the request to another node than the browser's WebSocket.
    /// Check the current stream before reading either the project's binding or its patches.
    async fn review_scope(
        &self,
        thread: ThreadId,
        log_id: &str,
    ) -> anyhow::Result<Option<ReviewScope>> {
        if log_id.is_empty() {
            return Ok(None);
        }
        let Some(row) = self.get(thread).await? else {
            return Ok(None);
        };
        let Some(stream) = streams::Entity::find_by_id(row.topic).one(&self.db).await? else {
            return Ok(None);
        };
        if stream.log_id != log_id {
            return Ok(None);
        }
        if row.team_workspace.is_some() || binding(&self.db, thread).await?.is_none() {
            return Ok(Some(ReviewScope::Ordinary));
        }
        Ok(Some(ReviewScope::Project(scope(thread, &stream.log_id))))
    }

    /// The saved comparisons of this thread and stream. An ordinary conversation has none.
    pub async fn change_history(
        &self,
        thread: ThreadId,
        log_id: &str,
    ) -> anyhow::Result<Option<ChangeHistory>> {
        let Some(scope) = self.review_scope(thread, log_id).await? else {
            return Ok(None);
        };
        let (project, turns) = match scope {
            ReviewScope::Ordinary => (false, Vec::new()),
            ReviewScope::Project(scope) => (true, index(&self.db, &scope).await?),
        };
        Ok(Some(ChangeHistory { project, turns }))
    }

    /// Only a saved comparison, never a new read of today's checkout.
    pub async fn turn_changes(
        &self,
        thread: ThreadId,
        log_id: &str,
        seq: u64,
    ) -> anyhow::Result<Option<TurnChanges>> {
        let Some(ReviewScope::Project(scope)) = self.review_scope(thread, log_id).await? else {
            return Ok(None);
        };
        let Some(bytes) = kv::get(&self.db, &scope, &seq.to_string())
            .await?
            .filter(|bytes| !bytes.is_empty())
        else {
            return Ok(None);
        };
        let changes: TurnChanges = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(changes.seq == seq);
        Ok(Some(changes))
    }
}

/// A second completion cannot replace a saved observation. The index and its bounded set of
/// detail rows change in one transaction.
#[cfg(target_os = "linux")]
async fn save(db: &DatabaseConnection, scope: &str, changes: TurnChanges) -> anyhow::Result<()> {
    let tx = fronde_db::begin_write(db).await?;
    let key = changes.seq.to_string();
    if kv::get(&tx, scope, &key).await?.is_some() {
        tx.rollback().await?;
        return Ok(());
    }
    let bytes = serde_json::to_vec(&changes)?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES);
    kv::set(&tx, scope, &key, bytes, None).await?;
    let mut turns = index(&tx, scope).await?;
    turns.insert(
        0,
        ChangeSummary {
            seq: changes.seq,
            files: changes.files.len(),
            additions: changes.files.iter().map(|file| file.additions).sum(),
            deletions: changes.files.iter().map(|file| file.deletions).sum(),
            partial: changes.partial,
        },
    );
    if turns.len() > KEEP {
        for expired in turns.drain(KEEP..) {
            // A queued wake can finish after a higher event number. Remember exactly which
            // comparisons expired, but keep no path or patch from any of them.
            kv::set(&tx, scope, &expired.seq.to_string(), Vec::new(), None).await?;
        }
    }
    kv::set(&tx, scope, "index", serde_json::to_vec(&turns)?, None).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(target_os = "linux")]
mod capture {
    use super::*;
    use crate::redact::Needles;
    use std::path::{Path, PathBuf};
    use tokio_util::sync::CancellationToken;

    pub(crate) struct Observation {
        data: PathBuf,
        binding: Binding,
        scope: String,
        seq: u64,
        before: Option<snapshot::Snapshot>,
    }

    impl Threads {
        pub(crate) async fn observe(
            &self,
            id: ThreadId,
            log_id: &str,
            seq: u64,
            work: &Path,
            cancel: &CancellationToken,
        ) -> Option<Observation> {
            // A team follow-up shares another thread's working directory. Never take that
            // thread's binding or publish its observations under a second id.
            if id == ThreadId::MAIN || work != crate::threads::thread_dirs(&self.data_dir, id).work
            {
                return None;
            }
            let binding = tokio::select! {
                biased;
                () = cancel.cancelled() => return None,
                binding = binding(&self.db, id) => binding,
            };
            let binding = match binding {
                Ok(found) => found?,
                Err(_) => {
                    tracing::warn!("cannot check the project binding of thread {id}");
                    return None;
                }
            };
            let data = self.data_dir.clone();
            let stop_scan = cancel.clone();
            let mut scan = tokio::task::spawn_blocking(move || {
                snapshot::take(&data, &binding, Some(&stop_scan))
            });
            let before = tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    // This stops a queued worker. A worker already reading checks the token.
                    scan.abort();
                    return None;
                }
                result = &mut scan => result.ok().and_then(Result::ok),
            };
            Some(Observation {
                data: self.data_dir.clone(),
                binding,
                scope: scope(id, log_id),
                seq,
                before,
            })
        }
    }

    impl Observation {
        pub(crate) async fn finish(self, db: DatabaseConnection, prior: Needles, current: Needles) {
            let Self {
                data,
                binding: registered,
                scope,
                seq,
                before,
            } = self;
            let patch = tokio::task::spawn_blocking(move || {
                let before = before?;
                let after = snapshot::take(&data, &registered, None).ok()?;
                Some(before.compare(after, &[&prior, &current]))
            })
            .await
            .ok()
            .flatten()
            .unwrap_or_else(Patch::unavailable);
            if binding(&db, registered.thread).await.ok().flatten() == Some(registered)
                && save(&db, &scope, patch.turn(seq)).await.is_err()
            {
                tracing::warn!(
                    "cannot keep the change history of thread {}",
                    registered.thread
                );
            }
        }
    }
}
