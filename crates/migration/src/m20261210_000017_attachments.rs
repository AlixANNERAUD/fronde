use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Attachments {
    Table,
    Id,
    Owner,
    ThreadId,
    Name,
    MediaType,
    Size,
    Sha256,
    CreatedAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Attachments::Table)
                    .col(text(Attachments::Id).primary_key())
                    .col(text(Attachments::Owner))
                    // Empty until a message sends the file.
                    .col(big_integer_null(Attachments::ThreadId))
                    .col(text(Attachments::Name))
                    .col(text(Attachments::MediaType))
                    .col(big_integer(Attachments::Size))
                    .col(text(Attachments::Sha256))
                    .col(timestamp(Attachments::CreatedAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Attachments::Table).to_owned())
            .await
    }
}
