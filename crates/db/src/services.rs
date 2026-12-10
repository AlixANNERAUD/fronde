//! Services and their origin-bound credentials.

pub mod browser_cookies;
pub mod journal;

use crate::master_key::Backends;
use crate::{DatabaseConnection, begin_write, secrets};
use anyhow::{Context as _, ensure};
use fronde_entity::{service_leases, service_origins, services};
use sea_orm::sea_query::Expr;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use secrecy::SecretString;

pub use fronde_entity::{service_origins::Model as AllowedOrigin, services::Model as Service};

const CREDENTIALS: &str = "credentials";

fn scope(service: &str, authority: &str) -> String {
    format!("service:{service}:{authority}")
}

pub async fn list(db: &DatabaseConnection) -> anyhow::Result<Vec<(Service, Vec<AllowedOrigin>)>> {
    Ok(services::Entity::find()
        .find_with_related(service_origins::Entity)
        .order_by_asc(services::Column::Name)
        .order_by_asc(service_origins::Column::Authority)
        .all(db)
        .await?)
}

pub async fn find(db: &DatabaseConnection, name: &str) -> anyhow::Result<Option<Service>> {
    Ok(services::Entity::find_by_id(name).one(db).await?)
}

pub async fn origin(
    db: &DatabaseConnection,
    service: &str,
    authority: &str,
) -> anyhow::Result<Option<AllowedOrigin>> {
    Ok(
        service_origins::Entity::find_by_id((service.to_owned(), authority.to_owned()))
            .one(db)
            .await?,
    )
}

pub async fn save_operations(
    db: &DatabaseConnection,
    service: &str,
    authority: &str,
    operations: String,
) -> anyhow::Result<bool> {
    let updated = service_origins::Entity::update_many()
        .col_expr(service_origins::Column::Operations, Expr::value(operations))
        .filter(service_origins::Column::Service.eq(service))
        .filter(service_origins::Column::Authority.eq(authority))
        .exec(db)
        .await?;
    Ok(updated.rows_affected == 1)
}

/// Remove a service and its credentials without opening the master key. Keep the write journal.
pub async fn remove(db: &DatabaseConnection, name: &str) -> anyhow::Result<bool> {
    use fronde_entity::secrets as sealed_secrets;

    let transaction = begin_write(db).await?;
    let origins = service_origins::Entity::find()
        .filter(service_origins::Column::Service.eq(name))
        .all(&transaction)
        .await?;
    for origin in origins {
        sealed_secrets::Entity::delete_many()
            .filter(sealed_secrets::Column::Scope.eq(scope(name, &origin.authority)))
            .exec(&transaction)
            .await?;
    }
    service_leases::Entity::delete_many()
        .filter(service_leases::Column::Service.eq(name))
        .exec(&transaction)
        .await?;
    service_origins::Entity::delete_many()
        .filter(service_origins::Column::Service.eq(name))
        .exec(&transaction)
        .await?;
    let removed = services::Entity::delete_by_id(name)
        .exec(&transaction)
        .await?
        .rows_affected
        > 0;
    if removed {
        secrets::clear_key_check_if_empty(&transaction).await?;
    }
    transaction.commit().await?;
    Ok(removed)
}

pub async fn credential(
    db: &DatabaseConnection,
    backends: Option<&Backends>,
    allowed: &AllowedOrigin,
) -> anyhow::Result<Option<SecretString>> {
    load_credential(db, backends, allowed, CREDENTIALS).await
}

async fn load_credential(
    db: &DatabaseConnection,
    backends: Option<&Backends>,
    allowed: &AllowedOrigin,
    name: &str,
) -> anyhow::Result<Option<SecretString>> {
    let sealed = secrets::load_sealed(db, &scope(&allowed.service, &allowed.authority)).await?;
    let Some(sealed) = sealed.into_iter().find(|row| row.name == name) else {
        return Ok(None);
    };
    ensure!(
        sealed.origin == allowed.origin,
        "The credentials are for another origin."
    );
    let backends = backends.context("The master key is not configured.")?;
    let key = backends
        .load(db)
        .await?
        .context("The master key is missing.")?;
    Ok(Some(sealed.open(&key)?))
}

#[derive(Debug)]
pub struct OriginConflict;

impl std::fmt::Display for OriginConflict {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .write_str("Use a different service name for another origin with the same authority.")
    }
}

impl std::error::Error for OriginConflict {}

/// Save the approved origin, credentials and settings together.
pub async fn save(
    db: &DatabaseConnection,
    backends: &Backends,
    allowed: AllowedOrigin,
    policy: Option<&str>,
    via: Option<&str>,
    credential: Option<&SecretString>,
) -> anyhow::Result<()> {
    let lock = if credential.is_some() {
        Some(backends.lock().await?)
    } else {
        None
    };
    let key = match &lock {
        Some(lock) => Some(backends.load_or_create_locked(db, lock).await?.0),
        None => None,
    };
    let transaction = begin_write(db).await?;
    let current = services::Entity::find_by_id(&allowed.service)
        .one(&transaction)
        .await?;
    let next_policy = policy.unwrap_or_else(|| current.as_ref().map_or("lease", |row| &row.policy));
    let next_via = via.unwrap_or_else(|| current.as_ref().map_or("direct", |row| &row.via));
    let existing =
        service_origins::Entity::find_by_id((allowed.service.clone(), allowed.authority.clone()))
            .one(&transaction)
            .await?;
    if existing
        .as_ref()
        .is_some_and(|row| row.origin != allowed.origin)
    {
        return Err(OriginConflict.into());
    }
    services::Entity::insert(services::ActiveModel {
        name: Set(allowed.service.clone()),
        policy: Set(next_policy.to_owned()),
        via: Set(next_via.to_owned()),
    })
    .on_conflict(
        OnConflict::column(services::Column::Name)
            .update_columns([services::Column::Policy, services::Column::Via])
            .to_owned(),
    )
    .exec(&transaction)
    .await?;
    if existing.is_none() {
        service_origins::Entity::insert(service_origins::ActiveModel {
            service: Set(allowed.service.clone()),
            authority: Set(allowed.authority.clone()),
            origin: Set(allowed.origin.clone()),
            ..Default::default()
        })
        .exec(&transaction)
        .await?;
    }
    if existing.is_none()
        || current
            .as_ref()
            .is_some_and(|row| row.policy != next_policy || row.via != next_via)
    {
        service_leases::Entity::delete_many()
            .filter(service_leases::Column::Service.eq(&allowed.service))
            .exec(&transaction)
            .await?;
    }
    if let Some((key, credential)) = key.as_deref().zip(credential) {
        secrets::set_in(
            &transaction,
            key,
            &scope(&allowed.service, &allowed.authority),
            CREDENTIALS,
            &allowed.origin,
            credential,
            None,
        )
        .await?;
    }
    transaction.commit().await?;
    drop(lock);
    Ok(())
}
