//! The browser sessions of the node origins (`[server] node_domain`): one row for each hand-over
//! token not used yet and for each session cookie of a node's origin. Removing a person or a node
//! removes their rows.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum NodeSessions {
    Table,
    Digest,
    Owner,
    NodeId,
    SignIn,
    Handover,
    ExpiresAt,
}

#[derive(DeriveIden)]
enum People {
    Table,
    Name,
}

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Id,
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
                    .table(NodeSessions::Table)
                    // The SHA-256 digest of the token or of the cookie value.
                    .col(text(NodeSessions::Digest).primary_key())
                    .col(text(NodeSessions::Owner))
                    .col(text(NodeSessions::NodeId))
                    // The digest of the owner's sign-in cookie value when the row was made. A new
                    // password changes that value.
                    .col(text(NodeSessions::SignIn))
                    // True while the row is a hand-over token that is not used yet.
                    .col(boolean(NodeSessions::Handover))
                    .col(timestamp(NodeSessions::ExpiresAt))
                    .foreign_key(
                        ForeignKey::create()
                            .from(NodeSessions::Table, NodeSessions::Owner)
                            .to(People::Table, People::Name)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .from(NodeSessions::Table, NodeSessions::NodeId)
                            .to(Nodes::Table, Nodes::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(NodeSessions::Table).to_owned())
            .await
    }
}
