use super::{AllowedOrigin, scope};
use crate::secret_store::{self, Place, Placed, Retention, SecretStore};
use crate::{DatabaseConnection, begin_write};
use anyhow::ensure;
use fronde_entity::{service_origins, services};
use sea_orm::EntityTrait as _;
use secrecy::SecretString;
use std::time::Duration;

pub(super) const NAME: &str = "browser-cookies";

pub async fn load(
    database: &DatabaseConnection,
    store: Option<&SecretStore>,
    origin: &AllowedOrigin,
) -> anyhow::Result<Placed<SecretString>> {
    super::load_credential(database, store, origin, NAME).await
}

/// How long the cookies of `origin` stay, without opening them.
pub async fn retention(
    database: &DatabaseConnection,
    store: Option<&SecretStore>,
    origin: &AllowedOrigin,
) -> anyhow::Result<Placed<Retention>> {
    let scope = scope(&origin.service, &origin.authority);
    let place = Place {
        scope: &scope,
        name: NAME,
    };
    secret_store::retention(database, store, place).await
}

/// Keeps the cookies of each origin for `lifetime`, or until removed.
pub async fn save(
    store: &SecretStore,
    service: &str,
    origins: &[(AllowedOrigin, SecretString)],
    lifetime: Option<Duration>,
) -> anyhow::Result<()> {
    let placing = store.placing(lifetime).await?;
    let transaction = begin_write(store.database()).await?;
    ensure!(
        services::Entity::find_by_id(service)
            .one(&transaction)
            .await?
            .is_some_and(|service| service.via == "browser"),
        "Connect the service again before exporting its cookies."
    );
    let scopes: Vec<_> = origins
        .iter()
        .map(|(origin, _)| scope(service, &origin.authority))
        .collect();
    for ((origin, cookies), scope) in origins.iter().zip(&scopes) {
        let current =
            service_origins::Entity::find_by_id((service.to_owned(), origin.authority.clone()))
                .one(&transaction)
                .await?;
        ensure!(
            current.is_some_and(|current| current.origin == origin.origin),
            "The service origins changed. Export the cookies again."
        );
        let place = Place { scope, name: NAME };
        placing
            .write(&transaction, place, &origin.origin, cookies)
            .await?;
    }
    transaction.commit().await?;
    for ((origin, cookies), scope) in origins.iter().zip(&scopes) {
        placing.committed(Place { scope, name: NAME }, &origin.origin, cookies);
    }
    Ok(())
}
