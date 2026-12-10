use super::{AllowedOrigin, scope};
use crate::master_key::Backends;
use crate::{DatabaseConnection, begin_write, secrets};
use anyhow::ensure;
use fronde_entity::{service_origins, services};
use sea_orm::EntityTrait as _;
use secrecy::SecretString;

const NAME: &str = "browser-cookies";

pub async fn load(
    database: &DatabaseConnection,
    backends: Option<&Backends>,
    origin: &AllowedOrigin,
) -> anyhow::Result<Option<SecretString>> {
    super::load_credential(database, backends, origin, NAME).await
}

pub async fn save(
    database: &DatabaseConnection,
    backends: &Backends,
    service: &str,
    origins: &[(AllowedOrigin, SecretString)],
) -> anyhow::Result<()> {
    let lock = backends.lock().await?;
    let (key, _) = backends.load_or_create_locked(database, &lock).await?;
    let transaction = begin_write(database).await?;
    ensure!(
        services::Entity::find_by_id(service)
            .one(&transaction)
            .await?
            .is_some_and(|service| service.via == "browser"),
        "Connect the service again before exporting its cookies."
    );
    for (origin, cookies) in origins {
        let current =
            service_origins::Entity::find_by_id((service.to_owned(), origin.authority.clone()))
                .one(&transaction)
                .await?;
        ensure!(
            current.is_some_and(|current| current.origin == origin.origin),
            "The service origins changed. Export the cookies again."
        );
        secrets::set_in(
            &transaction,
            &key,
            &scope(service, &origin.authority),
            NAME,
            &origin.origin,
            cookies,
            None,
        )
        .await?;
    }
    transaction.commit().await?;
    drop(lock);
    Ok(())
}
