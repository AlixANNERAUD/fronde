//! How a thread is organised: pinned, snoozed until a time, settled or marked unread. The
//! threads table has the column for archiving.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Threads {
    Table,
    Pinned,
    SnoozedUntil,
    SettledAt,
    UnreadMarkedAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    /// SQLite adds one column per statement.
    fn use_transaction(&self) -> Option<bool> {
        Some(true)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [
            boolean(Threads::Pinned).default(false).take(),
            timestamp_null(Threads::SnoozedUntil),
            timestamp_null(Threads::SettledAt),
            timestamp_null(Threads::UnreadMarkedAt),
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Threads::Table)
                        .add_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for column in [
            Threads::Pinned,
            Threads::SnoozedUntil,
            Threads::SettledAt,
            Threads::UnreadMarkedAt,
        ] {
            manager
                .alter_table(
                    Table::alter()
                        .table(Threads::Table)
                        .drop_column(column)
                        .to_owned(),
                )
                .await?;
        }
        Ok(())
    }
}
