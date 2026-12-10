//! The nodes that link to this node, and the pairing codes not used yet (ADR 0025). Only the
//! digests of codes and node tokens are stored.

use crate::DatabaseConnection;
use chrono::{DateTime, Utc};
use fronde_entity::{peer_pairing_codes, peers};
use sea_orm::{ActiveModelTrait, ColumnTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};

pub use peers::Model as Peer;

/// A node that pairs: the parts the node chose, and the digest of the token that it gets.
pub struct Pairing {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub token_digest: String,
}

/// Keeps the digest of a code until `expires_at`. Expired codes are removed at the same time.
pub async fn add_code(
    database: &DatabaseConnection,
    digest: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), DbErr> {
    peer_pairing_codes::Entity::delete_many()
        .filter(peer_pairing_codes::Column::ExpiresAt.lte(Utc::now()))
        .exec(database)
        .await?;
    peer_pairing_codes::Entity::insert(peer_pairing_codes::ActiveModel {
        digest: Set(digest.to_owned()),
        expires_at: Set(expires_at),
    })
    .exec(database)
    .await?;
    Ok(())
}

/// Uses the code of `digest`. False when there is no such code or it expired. One statement, so
/// that a code works once.
pub async fn use_code(database: &DatabaseConnection, digest: &str) -> Result<bool, DbErr> {
    let used = peer_pairing_codes::Entity::delete_many()
        .filter(peer_pairing_codes::Column::Digest.eq(digest))
        .filter(peer_pairing_codes::Column::ExpiresAt.gt(Utc::now()))
        .exec(database)
        .await?;
    Ok(used.rows_affected != 0)
}

/// Records a node that used a code. A node that pairs again gets its new token, and its old one
/// stops working.
pub async fn add(database: &DatabaseConnection, pairing: Pairing) -> Result<(), DbErr> {
    let transaction = crate::begin_write(database).await?;
    let exists = peers::Entity::find_by_id(pairing.id.as_str())
        .one(&transaction)
        .await?
        .is_some();
    let row = peers::ActiveModel {
        id: Set(pairing.id),
        name: Set(pairing.name),
        platform: Set(pairing.platform),
        token_digest: Set(pairing.token_digest),
        paired_at: Set(Utc::now()),
        last_seen: if exists {
            sea_orm::ActiveValue::NotSet
        } else {
            Set(None)
        },
    };
    if exists {
        row.update(&transaction).await?;
    } else {
        row.insert(&transaction).await?;
    }
    transaction.commit().await
}

pub async fn find(database: &DatabaseConnection, id: &str) -> Result<Option<Peer>, DbErr> {
    peers::Entity::find_by_id(id).one(database).await
}

pub async fn by_digest(
    database: &DatabaseConnection,
    token_digest: &str,
) -> Result<Option<Peer>, DbErr> {
    peers::Entity::find()
        .filter(peers::Column::TokenDigest.eq(token_digest))
        .one(database)
        .await
}

/// Every paired node, by name.
pub async fn list(database: &DatabaseConnection) -> Result<Vec<Peer>, DbErr> {
    peers::Entity::find()
        .order_by_asc(peers::Column::Name)
        .order_by_asc(peers::Column::Id)
        .all(database)
        .await
}

pub async fn remove(database: &DatabaseConnection, id: &str) -> Result<bool, DbErr> {
    Ok(peers::Entity::delete_by_id(id)
        .exec(database)
        .await?
        .rows_affected
        != 0)
}

/// Records that the node of this token is connected. False when the token is no longer valid.
pub async fn seen(database: &DatabaseConnection, token_digest: &str) -> Result<bool, DbErr> {
    let updated = peers::Entity::update_many()
        .col_expr(
            peers::Column::LastSeen,
            sea_orm::sea_query::Expr::value(Utc::now()),
        )
        .filter(peers::Column::TokenDigest.eq(token_digest))
        .exec(database)
        .await?;
    Ok(updated.rows_affected > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn pairing(token_digest: &str) -> Pairing {
        Pairing {
            id: "n1".into(),
            name: "laptop".into(),
            platform: "linux".into(),
            token_digest: token_digest.into(),
        }
    }

    #[tokio::test]
    async fn a_code_works_once_and_a_node_that_pairs_again_keeps_its_row() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open(directory.path()).await.unwrap();
        let valid = Utc::now() + Duration::minutes(10);
        add_code(&database, "code", valid).await.unwrap();
        add_code(&database, "old", Utc::now() - Duration::seconds(1))
            .await
            .unwrap();

        assert!(!use_code(&database, "wrong").await.unwrap());
        assert!(!use_code(&database, "old").await.unwrap());
        assert!(use_code(&database, "code").await.unwrap());
        assert!(!use_code(&database, "code").await.unwrap());
        add(&database, pairing("t1")).await.unwrap();
        assert!(seen(&database, "t1").await.unwrap());
        let first = by_digest(&database, "t1").await.unwrap().unwrap();
        assert!(first.last_seen.is_some());

        // The node pairs again: the new token replaces the old one, and it keeps its history.
        add(&database, pairing("t2")).await.unwrap();
        assert!(!seen(&database, "t1").await.unwrap());
        let second = find(&database, "n1").await.unwrap().unwrap();
        assert_eq!(second.token_digest, "t2");
        assert_eq!(second.last_seen, first.last_seen);
        assert_eq!(list(&database).await.unwrap().len(), 1);

        assert!(remove(&database, "n1").await.unwrap());
        assert!(!remove(&database, "n1").await.unwrap());
    }
}
