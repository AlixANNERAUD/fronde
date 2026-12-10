//! When a stored secret ends: `secrets.expires_at`, nullable. `NULL` is a secret kept until it
//! is removed, which every row from before is. An expiry is authenticated with the ciphertext
//! (`fronde_db::secrets`), so a row whose expiry was changed does not open.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Secrets {
    Table,
    ExpiresAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Secrets::Table)
                    .add_column(timestamp_null(Secrets::ExpiresAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Secrets::Table)
                    .drop_column(Secrets::ExpiresAt)
                    .to_owned(),
            )
            .await
    }
}
