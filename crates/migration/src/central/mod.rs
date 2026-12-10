//! Migrations of `central.db`, the database of `fronde-central`. The same rules apply as for
//! the node's: add a migration, never edit a pushed one, then run `mise run entities`, which
//! writes the entities of `fronde_entity::central`.

use sea_orm_migration::prelude::*;

mod m20261208_000001_central;
mod m20261210_000002_node_sessions;

/// Every migration of `central.db`, in the order they apply.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261208_000001_central::Migration),
            Box::new(m20261210_000002_node_sessions::Migration),
        ]
    }
}
