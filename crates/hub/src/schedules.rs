//! Recurring tasks and their local-time rules.

mod rule;

pub use rule::Rule;

mod tools;

pub(crate) use tools::tools;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use fronde_db::DatabaseConnection;
use fronde_entity::schedules;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, QueryOrder,
};

/// The schedules ready to run, including those missed while the node was down.
pub async fn due(
    db: &DatabaseConnection,
    now: DateTime<Utc>,
) -> anyhow::Result<Vec<schedules::Model>> {
    Ok(schedules::Entity::find()
        .filter(schedules::Column::Enabled.eq(true))
        .filter(schedules::Column::NextRun.lte(now))
        .order_by_asc(schedules::Column::NextRun)
        .order_by_asc(schedules::Column::Id)
        .all(db)
        .await?)
}

/// Every schedule, oldest first, for the settings page.
pub async fn list(db: &DatabaseConnection) -> anyhow::Result<Vec<schedules::Model>> {
    Ok(schedules::Entity::find()
        .order_by_asc(schedules::Column::Id)
        .all(db)
        .await?)
}

pub enum ScheduleChange {
    Saved,
    Missing,
    InvalidRule,
}

/// The owner's pause survives a restart. Only a transition back to enabled recalculates
/// the due time: a repeated request must not replace a retry set by the quota reserve.
pub async fn set_enabled(
    db: &DatabaseConnection,
    id: i64,
    enabled: bool,
    timezone: Tz,
) -> anyhow::Result<ScheduleChange> {
    // Take the same write lock as a scheduler tick before deciding which state to change.
    let tx = fronde_db::begin_write(db).await?;
    let Some(row) = schedules::Entity::find_by_id(id).one(&tx).await? else {
        return Ok(ScheduleChange::Missing);
    };
    if row.enabled != enabled {
        let mut change = schedules::ActiveModel {
            id: Set(id),
            enabled: Set(enabled),
            ..Default::default()
        };
        if enabled {
            let Ok(next) = Rule::parse(&row.rule).and_then(|rule| rule.next(Utc::now(), timezone))
            else {
                return Ok(ScheduleChange::InvalidRule);
            };
            change.next_run = Set(next.to_utc());
        }
        change.update(&tx).await?;
    }
    tx.commit().await?;
    Ok(ScheduleChange::Saved)
}

/// Removes schedule `id`: whether there was one. The settings page is the owner's own action,
/// so it asks no approval card, unlike `schedules_remove`.
pub async fn remove(db: &DatabaseConnection, id: i64) -> anyhow::Result<bool> {
    Ok(schedules::Entity::delete_by_id(id)
        .exec(db)
        .await?
        .rows_affected
        > 0)
}
