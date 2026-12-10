//! Services and their origin-bound credentials.

pub mod browser_cookies;
pub mod journal;

use crate::secret_store::{self, Place, Placed, Retention, SecretStore};
use crate::{DatabaseConnection, begin_write};
use fronde_entity::{service_leases, service_origins, services};
use sea_orm::sea_query::Expr;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use secrecy::SecretString;
use std::time::Duration;

pub use fronde_entity::{service_origins::Model as AllowedOrigin, services::Model as Service};

const CREDENTIALS: &str = "credentials";
/// The names that an origin of a service keeps secrets under.
const KINDS: [&str; 2] = [CREDENTIALS, browser_cookies::NAME];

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

/// Remove a service and its credentials, from the database and from the memory of `store`,
/// without opening the master key. Keep the write journal.
pub async fn remove(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    name: &str,
) -> anyhow::Result<bool> {
    let transaction = begin_write(db).await?;
    let origins = service_origins::Entity::find()
        .filter(service_origins::Column::Service.eq(name))
        .all(&transaction)
        .await?;
    let scopes: Vec<_> = origins
        .iter()
        .map(|origin| scope(name, &origin.authority))
        .collect();
    for scope in &scopes {
        for name in KINDS {
            secret_store::delete_place(&transaction, Place { scope, name }).await?;
        }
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
    transaction.commit().await?;
    if let Some(store) = store {
        for scope in &scopes {
            for name in KINDS {
                store.unplace(Place { scope, name });
            }
        }
    }
    Ok(removed)
}

/// The headers of `allowed`, if its owner entered some and they still last.
pub async fn credential(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    allowed: &AllowedOrigin,
) -> anyhow::Result<Placed<SecretString>> {
    load_credential(db, store, allowed, CREDENTIALS).await
}

/// How long the headers of `allowed` stay, without opening them.
pub async fn credential_retention(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    allowed: &AllowedOrigin,
) -> anyhow::Result<Placed<Retention>> {
    let scope = scope(&allowed.service, &allowed.authority);
    let place = Place {
        scope: &scope,
        name: CREDENTIALS,
    };
    secret_store::retention(db, store, place).await
}

async fn load_credential(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    allowed: &AllowedOrigin,
    name: &str,
) -> anyhow::Result<Placed<SecretString>> {
    let scope = scope(&allowed.service, &allowed.authority);
    let place = Place {
        scope: &scope,
        name,
    };
    secret_store::placed(db, store, place, &allowed.origin).await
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

/// Save the approved origin, credentials and settings together. A `credential` comes with its
/// lifetime, `None` for no end: [`SecretStore`] holds a short one in memory and seals a longer
/// one.
pub async fn save(
    store: &SecretStore,
    allowed: AllowedOrigin,
    policy: Option<&str>,
    via: Option<&str>,
    credential: Option<(&SecretString, Option<Duration>)>,
) -> anyhow::Result<()> {
    let db = store.database();
    let placing = match credential {
        Some((value, lifetime)) => Some((store.placing(lifetime).await?, value)),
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
    let scope = scope(&allowed.service, &allowed.authority);
    let place = Place {
        scope: &scope,
        name: CREDENTIALS,
    };
    if let Some((placing, value)) = &placing {
        placing
            .write(&transaction, place, &allowed.origin, value)
            .await?;
    }
    transaction.commit().await?;
    if let Some((placing, value)) = &placing {
        placing.committed(place, &allowed.origin, value);
    }
    Ok(())
}
