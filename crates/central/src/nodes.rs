//! The nodes people paired, and the one-time codes that pair them (ADR 0023). The central keeps
//! only the SHA-256 digests of codes and node tokens.

use chrono::Utc;
use fronde_entity::central::{nodes, pairing_codes};
use fronde_protocol::node::{PairRequest, PairResponse};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
};
use sha2::{Digest, Sha256};
use std::time::Duration;

/// How long a pairing code stays valid.
pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// The longest node name, in characters.
pub const MAX_NODE_NAME: usize = 64;

/// The longest platform name, in characters.
pub const MAX_PLATFORM: usize = 32;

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
    let text = crate::random_text(12)?;
    let row = pairing_codes::ActiveModel {
        digest: Set(digest(&text)),
        owner: Set(owner.to_owned()),
        expires_at: Set(Utc::now() + CODE_LIFETIME),
    };
    row.insert(db).await?;
    Ok(format!("{}-{}-{}", &text[..4], &text[4..8], &text[8..]))
}

/// Pairs the node of `request`: uses its code, and returns the node's new token. A node that
/// pairs again with the same owner gets a new token, and its old one stops working.
pub async fn pair(
    db: &DatabaseConnection,
    request: &PairRequest,
) -> anyhow::Result<Result<PairResponse, Refusal>> {
    if let Err(refusal) = check(request) {
        return Ok(Err(refusal));
    }
    let token = crate::random_hex(32)?;
    let transaction = fronde_db::begin_write(db).await?;
    let code = pairing_codes::Entity::find_by_id(digest(&normalize_code(&request.code)))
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
            node.token_digest = Set(digest(&token));
            node.paired_at = Set(Utc::now());
            node.update(&transaction).await?;
        }
        None => {
            let node = nodes::ActiveModel {
                id: Set(request.node_id.clone()),
                owner: Set(code.owner),
                name: Set(request.name.trim().to_owned()),
                platform: Set(request.platform.clone()),
                token_digest: Set(digest(&token)),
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
    by_digest(db, &digest(token)).await
}

pub(crate) async fn by_digest(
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

/// Records that the node is connected. False when its token is no longer valid.
pub(crate) async fn seen(db: &DatabaseConnection, node: &nodes::Model) -> anyhow::Result<bool> {
    let updated = nodes::Entity::update_many()
        .col_expr(
            nodes::Column::LastSeen,
            sea_orm::sea_query::Expr::value(Utc::now()),
        )
        .filter(nodes::Column::TokenDigest.eq(&node.token_digest))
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

/// Refuses a request whose node identifier, name or platform is not valid.
fn check(request: &PairRequest) -> Result<(), Refusal> {
    if uuid::Uuid::parse_str(&request.node_id).is_err() {
        return Err(Refusal::Invalid(
            "node_id must be a UUID; the node makes it once".into(),
        ));
    }
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NODE_NAME || name.chars().any(char::is_control)
    {
        return Err(Refusal::Invalid(format!(
            "the node name must have 1 to {MAX_NODE_NAME} characters and no control character"
        )));
    }
    let platform = &request.platform;
    if platform.is_empty()
        || platform.len() > MAX_PLATFORM
        || !platform
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(Refusal::Invalid(format!(
            "the platform must have 1 to {MAX_PLATFORM} ASCII letters, digits or '_'"
        )));
    }
    Ok(())
}

/// The code as the central made it: capitals, no dashes or spaces, and the letters that people
/// read as digits (O, I, L) as those digits.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// The SHA-256 digest of `text`, in hexadecimal.
fn digest(text: &str) -> String {
    crate::hex(&Sha256::digest(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_reads_as_typed() {
        assert_eq!(normalize_code("k7q2-abcd-ef12"), "K7Q2ABCDEF12");
        assert_eq!(normalize_code(" O1L I-0000 "), "01110000");
    }

    #[test]
    fn a_request_names_a_node() {
        let valid = PairRequest {
            code: "K7Q2-ABCD-EF12".into(),
            node_id: uuid::Uuid::new_v4().to_string(),
            name: "laptop".into(),
            platform: "linux".into(),
        };
        assert_eq!(check(&valid), Ok(()));
        for request in [
            PairRequest {
                node_id: "1".into(),
                ..valid.clone()
            },
            PairRequest {
                name: " ".into(),
                ..valid.clone()
            },
            PairRequest {
                name: "a\nb".into(),
                ..valid.clone()
            },
            PairRequest {
                platform: "linux x".into(),
                ..valid.clone()
            },
        ] {
            assert!(check(&request).is_err());
        }
    }
}
