use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Schedules {
    Table,
    Id,
    Title,
    Task,
    Rule,
    Provider,
    Account,
    CreatedAt,
    LastRun,
    NextRun,
    Enabled,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Schedules::Table)
                    .col(pk_auto(Schedules::Id))
                    .col(text(Schedules::Title))
                    .col(text(Schedules::Task))
                    .col(text(Schedules::Rule))
                    .col(text(Schedules::Provider))
                    .col(text_null(Schedules::Account))
                    .col(timestamp(Schedules::CreatedAt))
                    .col(timestamp_null(Schedules::LastRun))
                    .col(timestamp(Schedules::NextRun))
                    .col(boolean(Schedules::Enabled))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Schedules::Table).to_owned())
            .await
    }
}
