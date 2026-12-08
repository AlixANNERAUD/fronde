//! Applies Fronde's migrations to the SQLite database at the URL given as the first argument,
//! such as `sqlite://target/entities-schema/schema.db?mode=rwc`, or those of `central.db` when
//! the second argument is `central`. `mise run entities` uses it to get a schema to generate the
//! entities from, building only the SeaORM stack.

use fronde_migration::{Migrator, MigratorTrait};
use sea_orm_migration::sea_orm::Database;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::args()
        .nth(1)
        .ok_or("usage: migrate <database URL> [central], such as sqlite://schema.db?mode=rwc")?;
    let database = Database::connect(&url).await?;
    match std::env::args().nth(2).as_deref() {
        None => Migrator::up(&database, None).await?,
        Some("central") => fronde_migration::central::Migrator::up(&database, None).await?,
        Some(other) => return Err(format!("unknown database {other}: expected central").into()),
    }
    Ok(())
}
