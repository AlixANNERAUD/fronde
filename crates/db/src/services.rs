//! Services and their origin-bound credentials.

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

pub async fn credential(
    db: &DatabaseConnection,
    backends: Option<&Backends>,
    allowed: &AllowedOrigin,
) -> anyhow::Result<Option<SecretString>> {
    let sealed = secrets::load_sealed(db, &scope(&allowed.service, &allowed.authority)).await?;
    let Some(sealed) = sealed.into_iter().find(|row| row.name == CREDENTIALS) else {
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
    ensure!(
        existing
            .as_ref()
            .is_none_or(|row| row.origin == allowed.origin),
        "Use a different service name for another origin with the same authority."
    );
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
        )
        .await?;
    }
    transaction.commit().await?;
    drop(lock);
    Ok(())
}
