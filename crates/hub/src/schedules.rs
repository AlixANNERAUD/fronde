//! Recurring tasks and their local-time rules.

mod rule;

pub use rule::Rule;

mod tools;

pub(crate) use tools::tools;

use chrono::{DateTime, Utc};
use fronde_db::DatabaseConnection;
use fronde_entity::schedules;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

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

/// Removes schedule `id`: whether there was one. The settings page is the owner's own action,
/// so it asks no approval card, unlike `schedules_remove`.
pub async fn remove(db: &DatabaseConnection, id: i64) -> anyhow::Result<bool> {
    Ok(schedules::Entity::delete_by_id(id)
        .exec(db)
        .await?
        .rows_affected
        > 0)
}
