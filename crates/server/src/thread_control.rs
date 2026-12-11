//! The bridge between the hub's `threads_*` tools and the threads: the hub keeps no dependency
//! on `fronde-agent`, so the server hands it [`ThreadBridge`] over [`Threads`].

use async_trait::async_trait;
use chrono::Utc;
use fronde_agent::assistant::{AdminFromSubAgent, LastingInWake, SecretInWake};
use fronde_agent::threads::{
    Background, ChildEnd, ChildTask, Delegation, Organized, Refusal, ThreadId, Threads,
};
use fronde_hub::threads::{
    AccountStatus, AccountWindow, Child, NewChild, ProviderModels, ReadThread, Started,
    ThreadControl, ThreadError, Waited,
};
use fronde_protocol::Organization;
use fronde_protocol::usage::percent;
use fronde_requests::{Ask, Waiter};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// [`ThreadControl`] over the threads: every check of what a caller may reach is theirs.
pub struct ThreadBridge(pub Arc<Threads>);

/// What the hub tells the agent of `error`: a refusal as the threads word it, an unknown
/// thread and one out of reach alike, anything else a failure logged by the hub.
fn hub_error(error: anyhow::Error) -> ThreadError {
    if let Some(refused) = error.downcast_ref::<SecretInWake>() {
        return ThreadError::Refused(refused.to_string());
    }
    if let Some(refused) = error.downcast_ref::<LastingInWake>() {
        return ThreadError::Refused(refused.to_string());
    }
    if let Some(refused) = error.downcast_ref::<AdminFromSubAgent>() {
        return ThreadError::Refused(refused.to_string());
    }
    // The threads check these again when they apply a change, after the hub's own checks: a
    // snooze time can pass, or the owner can archive the thread, in between.
    match error.downcast_ref::<Refusal>() {
        Some(Refusal::SnoozeTime) => {
            return ThreadError::Refused(format!(
                "give snoozed_until an RFC 3339 time in the future, at most {} days ahead",
                fronde_protocol::MAX_SNOOZE_DAYS
            ));
        }
        Some(Refusal::Archived) => {
            return ThreadError::Refused(
                "the thread is archived: only the owner changes it, so leave it as it is".into(),
            );
        }
        _ => {}
    }
    match error.downcast_ref::<Delegation>() {
        Some(Delegation::NoSuchThread) => ThreadError::NoSuchThread,
        Some(refused) => ThreadError::Refused(refused.to_string()),
        None => ThreadError::Failed(error),
    }
}

/// Whether background work may run, as `threads_list` tells an agent before it tries.
pub fn background_text(background: &Background) -> String {
    match background {
        Background::Allowed { .. } => "allowed".to_owned(),
        Background::Paused(pause) => match pause.resets_at {
            Some(at) => format!(
                "paused until {}",
                fronde_protocol::usage::ceil_minute(at).format("%Y-%m-%d %H:%M UTC")
            ),
            None => "paused".to_owned(),
        },
        Background::Unknown => "unknown".to_owned(),
    }
}

#[async_trait]
impl ThreadControl for ThreadBridge {
    async fn delegation(&self, caller: ThreadId) -> Result<(), ThreadError> {
        self.0.check_delegate(caller).await.map_err(hub_error)
    }

    async fn providers(&self, caller: ThreadId) -> Result<Vec<ProviderModels>, ThreadError> {
        let Some(caller) = self.0.get(caller).await.map_err(hub_error)? else {
            return Err(ThreadError::NoSuchThread);
        };
        let mut providers = Vec::new();
        for id in self.0.providers() {
            // The account a sub-agent of the caller would spend on this provider: the caller's
            // own on its provider, the default on another. None, and no sub-agent runs there.
            let chosen = caller.account.as_deref().filter(|_| caller.provider == id);
            let account = self.0.account_on(id, chosen);
            let background = match &account {
                Some(account) => background_text(&self.0.background(account)),
                None => "no account".to_owned(),
            };
            let models = self.0.models(id).await.map_err(hub_error)?;
            providers.push(ProviderModels {
                id: id.to_owned(),
                models: models
                    .into_iter()
                    .map(|model| (model.id, model.name))
                    .collect(),
                background,
                account,
            });
        }
        Ok(providers)
    }

    fn accounts(&self) -> Vec<AccountStatus> {
        let now = Utc::now();
        self.0
            .loads()
            .into_iter()
            .map(|load| {
                let windows = load
                    .usage
                    .into_iter()
                    .flat_map(|reading| reading.now(now).windows)
                    .map(|window| AccountWindow {
                        kind: window.kind,
                        used: window.used.map(percent),
                        resets_at: window.resets_at,
                    })
                    .collect();
                let background = match load.background {
                    Background::Allowed { headroom } => {
                        format!("allowed (headroom {}%)", percent(headroom))
                    }
                    other => background_text(&other),
                };
                AccountStatus {
                    name: load.activity.account,
                    provider: load.activity.provider,
                    default: load.default,
                    windows,
                    background,
                    running: load.activity.running,
                    idle: load.activity.idle,
                    queued: load.activity.queued,
                }
            })
            .collect()
    }

    async fn start(
        &self,
        parent: ThreadId,
        turn: Option<u64>,
        child: NewChild,
    ) -> Result<Started, ThreadError> {
        let NewChild {
            task,
            title,
            kind,
            provider,
            account,
            model,
            client_request_id,
        } = child;
        let task = ChildTask {
            task,
            title,
            kind,
            provider,
            account,
            model,
            client_request_id,
        };
        let started = self
            .0
            .start_child(parent, turn, task)
            .await
            .map_err(hub_error)?;
        let status = match self.0.assistant(started.row.id).await {
            Ok(Some(assistant)) => assistant.status(),
            Ok(None) => return Err(ThreadError::NoSuchThread),
            Err(error) => return Err(hub_error(error)),
        };
        Ok(Started {
            thread: started.row.id,
            title: started.row.title,
            status,
            joined: started.joined,
            seq: started.seq,
        })
    }

    async fn send(
        &self,
        caller: ThreadId,
        turn: Option<u64>,
        thread: ThreadId,
        text: String,
    ) -> Result<u64, ThreadError> {
        self.0
            .send_child(caller, turn, thread, text)
            .await
            .map_err(hub_error)
    }

    async fn read(
        &self,
        caller: ThreadId,
        thread: ThreadId,
        after: u64,
    ) -> Result<ReadThread, ThreadError> {
        let (row, status, entries) = self
            .0
            .read_child(caller, thread, after)
            .await
            .map_err(hub_error)?;
        Ok(ReadThread {
            title: row.title,
            status,
            entries,
        })
    }

    async fn children(&self, caller: ThreadId) -> Result<(Vec<Child>, usize), ThreadError> {
        let (children, more) = self.0.children(caller).await.map_err(hub_error)?;
        let children = children
            .into_iter()
            .map(|(row, summary)| Child {
                thread: row.id,
                title: row.title,
                parent: row.parent,
                status: summary.status,
                provider: row.provider,
                model: row.model,
                archived: row.archived_at.is_some(),
                open_requests: summary.open_requests,
            })
            .collect();
        Ok((children, more))
    }

    async fn cancel(
        &self,
        caller: ThreadId,
        thread: ThreadId,
        reason: Option<String>,
    ) -> Result<bool, ThreadError> {
        self.0
            .cancel_child(caller, thread, reason.as_deref())
            .await
            .map_err(hub_error)
    }

    async fn organize(
        &self,
        caller: ThreadId,
        turn: Option<u64>,
        thread: ThreadId,
        change: Organization,
    ) -> Result<bool, ThreadError> {
        let organized = self
            .0
            .organize_for(caller, turn, thread, change)
            .await
            .map_err(hub_error)?;
        Ok(organized == Organized::AtTurnEnd)
    }

    async fn wait(
        &self,
        caller: ThreadId,
        caller_turn: Option<u64>,
        thread: ThreadId,
        seq: u64,
        timeout: Duration,
        cancelled: CancellationToken,
    ) -> Result<Waited, ThreadError> {
        let end = self
            .0
            .wait_child(caller, caller_turn, thread, seq, timeout, &cancelled)
            .await
            .map_err(hub_error)?;
        Ok(match end {
            ChildEnd::Ended { outcome, answer } => Waited::Ended { outcome, answer },
            ChildEnd::WaitingForUser => Waited::WaitingForUser,
            ChildEnd::Queued => Waited::Queued,
            ChildEnd::Woken => Waited::Woken,
            ChildEnd::TimedOut => Waited::TimedOut,
            ChildEnd::GaveUp => Waited::GaveUp,
        })
    }

    async fn ask(&self, caller: ThreadId, ask: Ask) -> Result<Option<Waiter>, ThreadError> {
        self.0.ask_during(caller, ask).await.map_err(hub_error)
    }

    async fn title(&self, thread: ThreadId) -> Option<String> {
        let row = self.0.get(thread).await.ok().flatten();
        row.map(|row| row.title).filter(|title| !title.is_empty())
    }

    async fn is_sub_agent(&self, thread: ThreadId) -> bool {
        match self.0.get(thread).await {
            Ok(Some(row)) => row.parent.is_some(),
            Ok(None) => true,
            Err(error) => {
                tracing::error!("cannot read thread {thread}: {error:#}");
                true
            }
        }
    }

    async fn is_owner_turn(&self, thread: ThreadId, turn: Option<u64>) -> bool {
        self.0.is_owner_turn(thread, turn).await
    }
}
