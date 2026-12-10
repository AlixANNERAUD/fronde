//! The folders where the owner always lets an agent run a command: one row per canonical folder,
//! `write` when the command may also write there.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum ExecApprovals {
    Table,
    Folder,
    Write,
    ApprovedAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(ExecApprovals::Table)
                    .col(text(ExecApprovals::Folder).primary_key())
                    .col(boolean(ExecApprovals::Write))
                    .col(timestamp(ExecApprovals::ApprovedAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(ExecApprovals::Table).to_owned())
            .await
    }
}
