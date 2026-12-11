//! How a thread is organised: pinned, snoozed until a time, settled or marked unread. A snoozed
//! or settled thread is active again once something happens in it: a message, a wake, a card or a
//! sub-agent's result ([`activate`]), or the end of its snooze ([`Threads::end_snoozes`]).

use anyhow::bail;
use chrono::{DateTime, TimeDelta, Utc};
use fronde_db::DatabaseConnection;
use fronde_entity::threads;
use fronde_protocol::{MAX_SNOOZE_DAYS, Organization};
use sea_orm::sea_query::Expr;
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter};

use super::{Delegation, Refusal, ThreadId, Threads};

/// When an agent's change applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Organized {
    Now,
    /// Once the thread's running turn ends well: a settle.
    AtTurnEnd,
}

impl Threads {
    /// Applies `change` to thread `id` now, as the owner asks. An archived thread only loses its
    /// unread mark. A snooze ends in the future, at most [`MAX_SNOOZE_DAYS`] days ahead. A
    /// settle or a snooze replaces the other, and a settle that waits for a turn's end.
    pub async fn organize(&self, id: ThreadId, change: Organization) -> anyhow::Result<()> {
        let row = self.existing(id).await?;
        if row.archived_at.is_some() && change != Organization::MarkRead {
            bail!(Refusal::Archived);
        }
        let now = Utc::now();
        if let Organization::Snooze { until } = change
            && !snoozes(now, until)
        {
            bail!(Refusal::SnoozeTime);
        }
        if matches!(
            change,
            Organization::Snooze { .. } | Organization::Settle | Organization::Unsettle
        ) {
            let open = self.open.lock().await.get(&id).cloned();
            if let Some(assistant) = open {
                assistant.forget_settle();
            }
        }
        write(&self.db, id, change, now).await?;
        self.changes.notify();
        Ok(())
    }

    /// [`Threads::organize`] as the agent of `caller` asks it, in its turn `turn`, for its own
    /// thread or a sub-agent of it. A settle of a thread in a turn waits for that turn's end.
    pub async fn organize_for(
        &self,
        caller: ThreadId,
        turn: Option<u64>,
        target: ThreadId,
        change: Organization,
    ) -> anyhow::Result<Organized> {
        let row = self.reachable(caller, target).await?;
        if row.archived_at.is_some() {
            bail!(Delegation::ArchivedThread);
        }
        if change == Organization::Settle {
            let open = self.open.lock().await.get(&target).cloned();
            if let Some(assistant) = open {
                let turn = turn.filter(|_| target == caller);
                if assistant.settle_at_turn_end(turn).await? {
                    return Ok(Organized::AtTurnEnd);
                }
            }
        }
        self.organize(target, change).await?;
        Ok(Organized::Now)
    }

    /// Makes the threads snoozed until `now` or before active again.
    pub async fn end_snoozes(&self, now: DateTime<Utc>) -> anyhow::Result<()> {
        let ended = threads::Entity::update_many()
            .col_expr(
                threads::Column::SnoozedUntil,
                Expr::value(None::<DateTime<Utc>>),
            )
            .filter(threads::Column::SnoozedUntil.lte(now))
            // An archived thread keeps its row as it was; archive wins in the list anyway.
            .filter(threads::Column::ArchivedAt.is_null())
            .exec(&self.db)
            .await?;
        if ended.rows_affected > 0 {
            self.changes.notify();
        }
        Ok(())
    }
}

/// Whether a thread may be snoozed at `now` until `until`.
fn snoozes(now: DateTime<Utc>, until: DateTime<Utc>) -> bool {
    until > now && until - now <= TimeDelta::days(MAX_SNOOZE_DAYS)
}

/// Writes `change` to thread `id`'s row. Its `updated_at` stays: organising a thread brings
/// nothing to read and does not move it in the list.
async fn write(
    db: &DatabaseConnection,
    id: ThreadId,
    change: Organization,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    use threads::Column;
    let none = || Expr::value(None::<DateTime<Utc>>);
    let columns = match change {
        Organization::Pin => vec![(Column::Pinned, Expr::value(true))],
        Organization::Unpin => vec![(Column::Pinned, Expr::value(false))],
        Organization::Snooze { until } => vec![
            (Column::SnoozedUntil, Expr::value(Some(until))),
            (Column::SettledAt, none()),
        ],
        Organization::Unsnooze => vec![(Column::SnoozedUntil, none())],
        Organization::Settle => vec![
            (Column::SettledAt, Expr::value(Some(now))),
            (Column::SnoozedUntil, none()),
        ],
        Organization::Unsettle => vec![(Column::SettledAt, none())],
        Organization::MarkUnread => vec![(Column::UnreadMarkedAt, Expr::value(Some(now)))],
        Organization::MarkRead => vec![(Column::UnreadMarkedAt, none())],
    };
    let mut update = threads::Entity::update_many().filter(Column::Id.eq(id.0));
    for (column, value) in columns {
        update = update.col_expr(column, value);
    }
    if update.exec(db).await?.rows_affected == 0 {
        bail!("no thread {id}");
    }
    Ok(())
}

/// Makes thread `id` active: neither snoozed nor settled. Whether it was either.
pub(crate) async fn activate(db: &DatabaseConnection, id: ThreadId) -> anyhow::Result<bool> {
    let none = || Expr::value(None::<DateTime<Utc>>);
    let changed = threads::Entity::update_many()
        .col_expr(threads::Column::SnoozedUntil, none())
        .col_expr(threads::Column::SettledAt, none())
        .filter(threads::Column::Id.eq(id.0))
        .filter(
            Condition::any()
                .add(threads::Column::SnoozedUntil.is_not_null())
                .add(threads::Column::SettledAt.is_not_null()),
        )
        .exec(db)
        .await?;
    Ok(changed.rows_affected > 0)
}

/// Settles thread `id`: the settle its turn asked for, at that turn's end.
/// Settles thread `id` at the end of its turn, unless the owner archived it meanwhile: the
/// thread would show settled again once brought back.
pub(crate) async fn settle(db: &DatabaseConnection, id: ThreadId) -> anyhow::Result<()> {
    threads::Entity::update_many()
        .col_expr(threads::Column::SettledAt, Expr::value(Some(Utc::now())))
        .col_expr(
            threads::Column::SnoozedUntil,
            Expr::value(None::<DateTime<Utc>>),
        )
        .filter(threads::Column::Id.eq(id.0))
        .filter(threads::Column::ArchivedAt.is_null())
        .exec(db)
        .await?;
    Ok(())
}
