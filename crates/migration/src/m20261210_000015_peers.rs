//! The nodes that a node accepts links from (ADR 0025), and the pairing codes not used yet. The
//! node keeps only the digests of the codes and of the node tokens.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Peers {
    Table,
    Id,
    Name,
    Platform,
    TokenDigest,
    PairedAt,
    LastSeen,
}

#[derive(DeriveIden)]
enum PeerPairingCodes {
    Table,
    Digest,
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
                    .table(Peers::Table)
                    .col(text(Peers::Id).primary_key())
                    .col(text(Peers::Name))
                    .col(text(Peers::Platform))
                    .col(text(Peers::TokenDigest).unique_key())
                    .col(timestamp(Peers::PairedAt))
                    .col(timestamp_null(Peers::LastSeen))
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(PeerPairingCodes::Table)
                    .col(text(PeerPairingCodes::Digest).primary_key())
                    .col(timestamp(PeerPairingCodes::ExpiresAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in [
            PeerPairingCodes::Table.into_iden(),
            Peers::Table.into_iden(),
        ] {
            manager
                .drop_table(Table::drop().table(table).to_owned())
                .await?;
        }
        Ok(())
    }
}
