use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum BrowserDevices {
    Table,
    Id,
    Name,
    Browser,
    ExtensionVersion,
    TokenHash,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(BrowserDevices::Table)
                    .col(text(BrowserDevices::Id).primary_key())
                    .col(text(BrowserDevices::Name))
                    .col(text(BrowserDevices::Browser))
                    .col(text(BrowserDevices::ExtensionVersion))
                    .col(binary(BrowserDevices::TokenHash))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(BrowserDevices::Table).to_owned())
            .await
    }
}
