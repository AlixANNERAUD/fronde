//! Database migrations of Fronde, written with SeaORM's schema builder (raw SQL only for FTS5).
//! They are embedded in the binary and applied when `fronde_db::open` opens the database.
//!
//! To change the schema, add a migration rather than editing one that was pushed: databases
//! that already applied it would never see the change. Name it `mYYYYMMDD_NNNNNN_purpose`,
//! append it to [`Migrator::migrations`], then run `mise run entities` to regenerate the
//! `fronde-entity` crate from the migrated schema (entities are never edited by hand).

pub use sea_orm_migration::prelude::*;

pub mod central;

mod m20261117_000001_kv;
mod m20261117_000002_memory_fts;
mod m20261117_000003_streams;
mod m20261117_000004_approvals;
mod m20261117_000005_secrets;
mod m20261117_000006_requests;
mod m20261117_000007_requests_retry_index;
mod m20261117_000008_threads;
mod m20261117_000009_stream_entries_at;
mod m20261120_000010_threads_account;
mod m20261208_000011_services;
mod m20261208_000012_team_workspace;
mod m20261209_000013_schedules;
mod m20261209_000014_browser_devices;
mod m20261210_000015_peers;
mod m20261210_000016_secret_expiry;
mod m20261210_000017_attachments;
mod m20261211_000018_thread_organization;
mod m20261211_000019_exec_approvals;

/// Every migration of Fronde, in the order they apply.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20261117_000001_kv::Migration),
            Box::new(m20261117_000002_memory_fts::Migration),
            Box::new(m20261117_000003_streams::Migration),
            Box::new(m20261117_000004_approvals::Migration),
            Box::new(m20261117_000005_secrets::Migration),
            Box::new(m20261117_000006_requests::Migration),
            Box::new(m20261117_000007_requests_retry_index::Migration),
            Box::new(m20261117_000008_threads::Migration),
            Box::new(m20261117_000009_stream_entries_at::Migration),
            Box::new(m20261120_000010_threads_account::Migration),
            Box::new(m20261208_000011_services::Migration),
            Box::new(m20261208_000012_team_workspace::Migration),
            Box::new(m20261209_000013_schedules::Migration),
            Box::new(m20261209_000014_browser_devices::Migration),
            Box::new(m20261210_000015_peers::Migration),
            Box::new(m20261210_000016_secret_expiry::Migration),
            Box::new(m20261210_000017_attachments::Migration),
            Box::new(m20261211_000018_thread_organization::Migration),
            Box::new(m20261211_000019_exec_approvals::Migration),
        ]
    }
}
