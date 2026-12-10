//! The nodes people paired, and the one-time codes that pair them (ADR 0023). The central keeps
//! only the SHA-256 digests of codes and node tokens.

use async_trait::async_trait;
use chrono::Utc;
use fronde_entity::central::{nodes, pairing_codes};
use fronde_link::pairing;
use fronde_link::registry::{Node, Store};
use fronde_protocol::node::{PairRequest, PairResponse};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
};

pub use fronde_link::pairing::{CODE_LIFETIME, MAX_NODE_NAME, MAX_PLATFORM};

/// Why a pairing was refused. The text says what to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The code is wrong, used or expired.
    Code,
    /// A field of the request is not valid.
    Invalid(String),
    /// The node is paired to another person.
    OtherOwner,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Code => f.write_str(
                "the pairing code is wrong, used or expired; make a new one on the central's \
                 page (Ajouter une machine)",
            ),
            Refusal::Invalid(why) => f.write_str(why),
            Refusal::OtherOwner => f.write_str(
                "this node is paired to another person; ask them to remove it on the central's \
                 page first",
            ),
        }
    }
}

/// Makes a pairing code for `owner`, valid for [`CODE_LIFETIME`], such as `K7Q2-ABCD-EF12`
/// (60 bits). Expired codes are removed at the same time.
pub async fn new_code(db: &DatabaseConnection, owner: &str) -> anyhow::Result<String> {
    remove_expired_codes(db).await?;
    let (code, digest) = pairing::new_code()?;
    let row = pairing_codes::ActiveModel {
        digest: Set(digest),
        owner: Set(owner.to_owned()),
        expires_at: Set(Utc::now() + CODE_LIFETIME),
    };
    row.insert(db).await?;
    Ok(code)
}

/// Pairs the node of `request`: uses its code, and returns the node's new token. A node that
/// pairs again with the same owner gets a new token, and its old one stops working.
pub async fn pair(
    db: &DatabaseConnection,
    request: &PairRequest,
) -> anyhow::Result<Result<PairResponse, Refusal>> {
    if let Err(why) = pairing::check(request) {
        return Ok(Err(Refusal::Invalid(why)));
    }
    let (token, token_digest) = pairing::new_token()?;
    let transaction = fronde_db::begin_write(db).await?;
    let code = pairing_codes::Entity::find_by_id(pairing::code_digest(&request.code))
        .one(&transaction)
        .await?;
    let Some(code) = code.filter(|code| code.expires_at > Utc::now()) else {
        return Ok(Err(Refusal::Code));
    };
    pairing_codes::Entity::delete_by_id(code.digest.clone())
        .exec(&transaction)
        .await?;
    let existing = nodes::Entity::find_by_id(request.node_id.clone())
        .one(&transaction)
        .await?;
    match existing {
        Some(node) if node.owner != code.owner => {
            // The code is used all the same: it was shown to someone who tried it.
            transaction.commit().await?;
            return Ok(Err(Refusal::OtherOwner));
        }
        Some(node) => {
            let mut node: nodes::ActiveModel = node.into();
            node.name = Set(request.name.trim().to_owned());
            node.platform = Set(request.platform.clone());
            node.token_digest = Set(token_digest);
            node.paired_at = Set(Utc::now());
            node.update(&transaction).await?;
        }
        None => {
            let node = nodes::ActiveModel {
                id: Set(request.node_id.clone()),
                owner: Set(code.owner),
                name: Set(request.name.trim().to_owned()),
                platform: Set(request.platform.clone()),
                token_digest: Set(token_digest),
                paired_at: Set(Utc::now()),
                last_seen: Set(None),
            };
            node.insert(&transaction).await?;
        }
    }
    transaction.commit().await?;
    Ok(Ok(PairResponse { token }))
}

/// The node whose token is `token`, if any.
pub async fn by_token(
    db: &DatabaseConnection,
    token: &str,
) -> anyhow::Result<Option<nodes::Model>> {
    by_digest(db, &pairing::digest(token)).await
}

async fn by_digest(
    db: &DatabaseConnection,
    token_digest: &str,
) -> anyhow::Result<Option<nodes::Model>> {
    Ok(nodes::Entity::find()
        .filter(nodes::Column::TokenDigest.eq(token_digest))
        .one(db)
        .await?)
}

/// The nodes of `owner`, by name.
pub async fn of(db: &DatabaseConnection, owner: &str) -> anyhow::Result<Vec<nodes::Model>> {
    Ok(nodes::Entity::find()
        .filter(nodes::Column::Owner.eq(owner))
        .order_by_asc(nodes::Column::Name)
        .order_by_asc(nodes::Column::Id)
        .all(db)
        .await?)
}

/// Removes the node `id` of `owner`. True when there was one.
pub async fn remove(db: &DatabaseConnection, owner: &str, id: &str) -> anyhow::Result<bool> {
    let removed = nodes::Entity::delete_many()
        .filter(nodes::Column::Id.eq(id))
        .filter(nodes::Column::Owner.eq(owner))
        .exec(db)
        .await?;
    Ok(removed.rows_affected > 0)
}

/// Records that the node of this token is connected. False when the token is no longer valid.
async fn seen(db: &DatabaseConnection, token_digest: &str) -> anyhow::Result<bool> {
    let updated = nodes::Entity::update_many()
        .col_expr(
            nodes::Column::LastSeen,
            sea_orm::sea_query::Expr::value(Utc::now()),
        )
        .filter(nodes::Column::TokenDigest.eq(token_digest))
        .exec(db)
        .await?;
    Ok(updated.rows_affected > 0)
}

async fn remove_expired_codes(db: &DatabaseConnection) -> anyhow::Result<()> {
    pairing_codes::Entity::delete_many()
        .filter(pairing_codes::Column::ExpiresAt.lte(Utc::now()))
        .exec(db)
        .await?;
    Ok(())
}

/// The node of a row, as the registry of connected nodes knows it.
pub(crate) fn registered(node: &nodes::Model) -> Node {
    Node {
        id: node.id.clone(),
        name: node.name.clone(),
        token_digest: node.token_digest.clone(),
    }
}

/// The paired nodes of `central.db`, for the registry of connected nodes.
pub(crate) struct NodeStore(pub(crate) DatabaseConnection);

#[async_trait]
impl Store for NodeStore {
    async fn by_digest(&self, token_digest: &str) -> anyhow::Result<Option<Node>> {
        Ok(by_digest(&self.0, token_digest)
            .await?
            .as_ref()
            .map(registered))
    }

    async fn seen(&self, token_digest: &str) -> anyhow::Result<bool> {
        seen(&self.0, token_digest).await
    }
}
