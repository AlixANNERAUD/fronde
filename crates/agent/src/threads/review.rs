//! The personal node's owner can stop author retries, not grant new ones.

use anyhow::{bail, ensure};
use fronde_db::kv;
use fronde_protocol::WokenBy;
use fronde_protocol::team::TaskKind;
use sea_orm::ConnectionTrait;
use serde::Serialize;

use super::{Delegation, StartedBy, ThreadRow, Threads};
use crate::assistant::Assistant;

const SCOPE: &str = "delegated-review-v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnRejection {
    #[default]
    Node,
    Stop,
}

impl OnRejection {
    /// A missing override inherits the node policy. An unreadable one does not.
    pub async fn read(db: &impl ConnectionTrait, owner: &str) -> anyhow::Result<Self> {
        ensure!(!owner.trim().is_empty(), "missing review preference owner");
        match kv::get(db, SCOPE, owner).await?.as_deref() {
            None => Ok(Self::Node),
            Some(b"stop") => Ok(Self::Stop),
            Some(_) => bail!("invalid review preference"),
        }
    }

    pub async fn save(self, db: &impl ConnectionTrait, owner: &str) -> anyhow::Result<()> {
        Self::read(db, owner).await?;
        match self {
            Self::Node => {
                kv::delete(db, SCOPE, owner).await?;
            }
            Self::Stop => kv::set(db, SCOPE, owner, b"stop".to_vec(), None).await?,
        }
        Ok(())
    }
}

impl Threads {
    /// Set once at startup for a signed-in personal node, never from a thread or tool request.
    pub fn bind_review_owner(&self, owner: String) -> anyhow::Result<()> {
        ensure!(!owner.trim().is_empty(), "missing review preference owner");
        ensure!(
            self.review_owner.set(owner).is_ok(),
            "review owner already set"
        );
        Ok(())
    }

    /// Only a new writing delegation from this owner's direct chat takes a snapshot.
    pub(super) async fn origin_and_review_preference(
        &self,
        parent: &ThreadRow,
        assistant: &Assistant,
        turn: Option<u64>,
        kind: Option<TaskKind>,
    ) -> anyhow::Result<(Option<WokenBy>, OnRejection)> {
        if let (Some(owner), Some(seq)) = (self.review_owner.get(), turn)
            && kind.is_some_and(TaskKind::can_write)
            && parent.parent.is_none()
            && parent.started_by == StartedBy::User
        {
            let (from_chat, origin) = assistant.active_caller(seq).await?;
            if !from_chat {
                return Ok((origin, OnRejection::Node));
            }
            let saved = OnRejection::read(&self.db, owner).await;
            // Do not dispatch if the owner stopped the turn during the lookup.
            let (from_chat, origin) = assistant.active_caller(seq).await?;
            ensure!(from_chat, Delegation::TurnOver);
            return Ok((origin, saved.map_err(|_| Delegation::ReviewPreference)?));
        }
        Ok((assistant.origin_of(turn).await?, OnRejection::Node))
    }
}
