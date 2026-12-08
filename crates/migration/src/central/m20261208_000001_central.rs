//! The people the central signs in, the nodes they paired, and the pairing codes not used yet.
//! A person's name is the key: the central does not rename people. Removing a person removes
//! their nodes and codes.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum People {
    Table,
    Name,
    PasswordHash,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Id,
    Owner,
    Name,
    Platform,
    TokenDigest,
    PairedAt,
    LastSeen,
}

#[derive(DeriveIden)]
enum PairingCodes {
    Table,
    Digest,
    Owner,
    ExpiresAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    fn use_transaction(&self) -> Option<bool> {
        Some(true)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(People::Table)
                    .col(text(People::Name).primary_key())
                    .col(text(People::PasswordHash))
                    .col(timestamp(People::CreatedAt))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(Nodes::Table)
                    .col(text(Nodes::Id).primary_key())
                    .col(text(Nodes::Owner))
                    .col(text(Nodes::Name))
                    .col(text(Nodes::Platform))
                    .col(text(Nodes::TokenDigest).unique_key())
                    .col(timestamp(Nodes::PairedAt))
                    .col(timestamp_null(Nodes::LastSeen))
                    .foreign_key(
                        ForeignKey::create()
                            .from(Nodes::Table, Nodes::Owner)
                            .to(People::Table, People::Name)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(PairingCodes::Table)
                    .col(text(PairingCodes::Digest).primary_key())
                    .col(text(PairingCodes::Owner))
                    .col(timestamp(PairingCodes::ExpiresAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(PairingCodes::Table, PairingCodes::Owner)
                            .to(People::Table, People::Name)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            PairingCodes::Table.into_iden(),
            Nodes::Table.into_iden(),
            People::Table.into_iden(),
        ] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}
