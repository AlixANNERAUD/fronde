//! The sessions of the node origins (`[server] node_domain`, ADR 0023). A session belongs to one
//! person and one node. The central keeps only the SHA-256 digests of hand-over tokens and session
//! cookies, in `central.db`, so that a sign-out, a removal or a new password ends them.

use crate::web::{COOKIE_LIFETIME, cookie_value};
use chrono::Utc;
use fronde_entity::central::{node_sessions, nodes, people};
use fronde_link::pairing;
use sea_orm::sea_query::Expr;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use std::time::Duration;

/// The cookie of the origin of a node. `__Host-` keeps a page of another node from setting it.
pub(crate) const COOKIE: &str = "__Host-fronde_node_session";

/// How long a hand-over token waits for the browser to follow it.
const HANDOVER_LIFETIME: Duration = Duration::from_secs(60);

/// A session is extended when less than this long is left of its full lifetime.
const RENEW_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// A session that holds: its owner, its node and whether it was just extended.
pub(crate) struct Session {
    pub person: people::Model,
    pub node: nodes::Model,
    pub renewed: bool,
}

/// What the owner's sign-in was when a row was made: a new password changes it.
fn sign_in_digest(person: &people::Model) -> String {
    pairing::digest(&cookie_value(person))
}

/// A token that opens the origin of the node `node_id` once, within [`HANDOVER_LIFETIME`], for
/// `person`. The caller checked that the node is theirs. Expired rows are removed at the same
/// time.
pub(crate) async fn hand_over(
    db: &DatabaseConnection,
    person: &people::Model,
    node_id: &str,
) -> anyhow::Result<String> {
    node_sessions::Entity::delete_many()
        .filter(node_sessions::Column::ExpiresAt.lte(Utc::now()))
        .exec(db)
        .await?;
    let (token, digest) = pairing::new_token()?;
    node_sessions::ActiveModel {
        digest: Set(digest),
        owner: Set(person.name.clone()),
        node_id: Set(node_id.to_owned()),
        sign_in: Set(sign_in_digest(person)),
        handover: Set(true),
        expires_at: Set(Utc::now() + HANDOVER_LIFETIME),
    }
    .insert(db)
    .await?;
    Ok(token)
}

/// Uses the hand-over token for the node `node_id`: the value of the session cookie. One update
/// does the exchange, so that a token works once.
pub(crate) async fn enter(
    db: &DatabaseConnection,
    token: &str,
    node_id: &str,
) -> anyhow::Result<Option<String>> {
    let (session, digest) = pairing::new_token()?;
    let updated = node_sessions::Entity::update_many()
        .col_expr(node_sessions::Column::Digest, Expr::value(digest))
        .col_expr(node_sessions::Column::Handover, Expr::value(false))
        .col_expr(
            node_sessions::Column::ExpiresAt,
            Expr::value(Utc::now() + COOKIE_LIFETIME),
        )
        .filter(node_sessions::Column::Digest.eq(pairing::digest(token)))
        .filter(node_sessions::Column::NodeId.eq(node_id))
        .filter(node_sessions::Column::Handover.eq(true))
        .filter(node_sessions::Column::ExpiresAt.gt(Utc::now()))
        .exec(db)
        .await?;
    Ok((updated.rows_affected == 1).then_some(session))
}

/// The session whose cookie is `value`, if it holds for the node `node_id`: it is not expired,
/// its owner's password did not change, and the node is still theirs.
pub(crate) async fn find(
    db: &DatabaseConnection,
    value: &str,
    node_id: &str,
) -> anyhow::Result<Option<Session>> {
    let Some(row) = node_sessions::Entity::find_by_id(pairing::digest(value))
        .one(db)
        .await?
        .filter(|row| !row.handover && row.node_id == node_id && row.expires_at > Utc::now())
    else {
        return Ok(None);
    };
    let Some(person) = crate::people::find(db, &row.owner)
        .await?
        .filter(|person| sign_in_digest(person) == row.sign_in)
    else {
        return Ok(None);
    };
    let Some(node) = nodes::Entity::find_by_id(node_id.to_owned())
        .one(db)
        .await?
        .filter(|node| node.owner == person.name)
    else {
        return Ok(None);
    };
    let full = Utc::now() + COOKIE_LIFETIME;
    let renewed = row.expires_at < full - RENEW_AFTER;
    if renewed {
        node_sessions::Entity::update_many()
            .col_expr(node_sessions::Column::ExpiresAt, Expr::value(full))
            .filter(node_sessions::Column::Digest.eq(row.digest))
            .exec(db)
            .await?;
    }
    Ok(Some(Session {
        person,
        node,
        renewed,
    }))
}

/// Ends every session of `owner` and every hand-over token of theirs that is not used yet.
pub(crate) async fn end_all(db: &DatabaseConnection, owner: &str) -> anyhow::Result<()> {
    node_sessions::Entity::delete_many()
        .filter(node_sessions::Column::Owner.eq(owner))
        .exec(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fronde_protocol::node::PairRequest;

    async fn setup() -> (tempfile::TempDir, DatabaseConnection, people::Model, String) {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open(directory.path()).await.unwrap();
        crate::people::add(&db, "maman").await.unwrap();
        let node_id = uuid::Uuid::new_v4().to_string();
        let request = PairRequest {
            code: crate::nodes::new_code(&db, "maman").await.unwrap(),
            node_id: node_id.clone(),
            name: "laptop".into(),
            platform: "linux".into(),
        };
        crate::nodes::pair(&db, &request).await.unwrap().unwrap();
        let person = crate::people::find(&db, "maman").await.unwrap().unwrap();
        (directory, db, person, node_id)
    }

    /// Moves the end of every row to `from_now`, which can be negative.
    async fn expire_in(db: &DatabaseConnection, from_now: chrono::TimeDelta) {
        node_sessions::Entity::update_many()
            .col_expr(
                node_sessions::Column::ExpiresAt,
                Expr::value(Utc::now() + from_now),
            )
            .exec(db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_hand_over_token_works_once_for_its_node_until_it_expires() {
        let (_directory, db, person, id) = setup().await;
        let token = hand_over(&db, &person, &id).await.unwrap();
        // A hand-over token is not a session cookie.
        assert!(find(&db, &token, &id).await.unwrap().is_none());
        assert!(enter(&db, &token, "another").await.unwrap().is_none());
        let session = enter(&db, &token, &id).await.unwrap().unwrap();
        assert!(enter(&db, &token, &id).await.unwrap().is_none());
        assert!(find(&db, &session, &id).await.unwrap().is_some());
        assert!(find(&db, &session, "another").await.unwrap().is_none());

        let token = hand_over(&db, &person, &id).await.unwrap();
        expire_in(&db, -chrono::TimeDelta::seconds(1)).await;
        assert!(enter(&db, &token, &id).await.unwrap().is_none());
        assert!(find(&db, &session, &id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_visit_extends_an_old_session_only() {
        let (_directory, db, person, id) = setup().await;
        let token = hand_over(&db, &person, &id).await.unwrap();
        let session = enter(&db, &token, &id).await.unwrap().unwrap();
        assert!(!find(&db, &session, &id).await.unwrap().unwrap().renewed);
        expire_in(&db, chrono::TimeDelta::days(2)).await;
        assert!(find(&db, &session, &id).await.unwrap().unwrap().renewed);
        assert!(!find(&db, &session, &id).await.unwrap().unwrap().renewed);
    }

    #[tokio::test]
    async fn a_new_password_or_a_removal_ends_a_session() {
        let (_directory, db, person, id) = setup().await;
        let token = hand_over(&db, &person, &id).await.unwrap();
        let session = enter(&db, &token, &id).await.unwrap().unwrap();
        crate::people::reset(&db, "maman").await.unwrap();
        assert!(find(&db, &session, &id).await.unwrap().is_none());

        let person = crate::people::find(&db, "maman").await.unwrap().unwrap();
        let token = hand_over(&db, &person, &id).await.unwrap();
        assert!(crate::nodes::remove(&db, "maman", &id).await.unwrap());
        assert!(
            node_sessions::Entity::find()
                .all(&db)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(enter(&db, &token, &id).await.unwrap().is_none());
    }
}
