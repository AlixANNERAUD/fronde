//! Paired browser devices. Only a digest of the device token is stored.

use crate::DatabaseConnection;
use fronde_entity::browser_devices;
use sea_orm::{DbErr, EntityTrait, QueryOrder, Set};

pub use browser_devices::Model as Device;

pub async fn add(database: &DatabaseConnection, device: Device) -> Result<(), DbErr> {
    browser_devices::Entity::insert(browser_devices::ActiveModel {
        id: Set(device.id),
        name: Set(device.name),
        browser: Set(device.browser),
        extension_version: Set(device.extension_version),
        token_hash: Set(device.token_hash),
    })
    .exec(database)
    .await?;
    Ok(())
}

pub async fn find(database: &DatabaseConnection, id: &str) -> Result<Option<Device>, DbErr> {
    browser_devices::Entity::find_by_id(id).one(database).await
}

pub async fn list(database: &DatabaseConnection) -> Result<Vec<Device>, DbErr> {
    browser_devices::Entity::find()
        .order_by_asc(browser_devices::Column::Name)
        .order_by_asc(browser_devices::Column::Id)
        .all(database)
        .await
}

pub async fn remove(database: &DatabaseConnection, id: &str) -> Result<bool, DbErr> {
    Ok(browser_devices::Entity::delete_by_id(id)
        .exec(database)
        .await?
        .rows_affected
        != 0)
}
