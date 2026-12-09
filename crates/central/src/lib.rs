//! `fronde-central`: signs people in and relays their browsers' traffic to their nodes
//! (ADR 0001, ADR 0023). It runs no agent and stores no conversation. Its database is
//! `<data>/central.db`.

pub mod config;
pub mod nodes;
pub mod people;

mod links;
mod pages;
mod relay;
mod web;

pub use sea_orm::DatabaseConnection;
pub use web::{Central, router};

use anyhow::Context;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

/// The database's file name in the data directory.
pub const DATABASE: &str = "central.db";

/// Opens `<data_dir>/central.db`, creating the directory and the file when missing, and applies
/// the pending migrations.
pub async fn open(data_dir: &Path) -> anyhow::Result<DatabaseConnection> {
    prepare_data_directory(data_dir)?;
    open_database(data_dir).await
}

async fn open_database(data_dir: &Path) -> anyhow::Result<DatabaseConnection> {
    fronde_db::open_file::<fronde_migration::central::Migrator>(&data_dir.join(DATABASE)).await
}

fn prepare_data_directory(data_dir: &Path) -> anyhow::Result<()> {
    let fix = "set [data] dir to a directory that the user running fronde-central owns";
    fronde_fs::create_dir_all(data_dir)
        .with_context(|| format!("cannot create {}; {fix}", data_dir.display()))?;
    fronde_fs::tighten_dir(data_dir)
        .with_context(|| format!("cannot make {} private; {fix}", data_dir.display()))
}

/// Opens the database, listens on `[server] listen`, and serves until the returned task stops.
pub async fn start(
    config: config::Config,
) -> anyhow::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listen = config.server.listen;
    if !listen.ip().to_canonical().is_loopback() && !config.server.secure_cookie {
        anyhow::bail!(
            "set [server] secure_cookie = true and serve the central behind an HTTPS reverse proxy when listening outside loopback"
        );
    }
    // Held as long as the central runs: one process per data directory.
    prepare_data_directory(&config.data.dir)?;
    let running = fronde_db::running::claim(&config.data.dir, "fronde-central serve")?;
    let db = open_database(&config.data.dir).await?;
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    let address = listener.local_addr()?;
    let app = router(Arc::new(Central::new(db, config.server.secure_cookie)));
    let handle = tokio::spawn(async move {
        let _running = running;
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!("the server stopped: {error}");
        }
    });
    Ok((address, handle))
}

/// The letters of the codes and passwords the central makes: Crockford's base 32, without the
/// letters people mistake for digits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// `length` random characters of [`ALPHABET`], 5 bits each.
pub(crate) fn random_text(length: usize) -> anyhow::Result<String> {
    let mut bytes = zeroize::Zeroizing::new(vec![0u8; length]);
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    // 256 is a multiple of 32: each character is uniform.
    Ok(bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
        .collect())
}

/// `length` random bytes in hexadecimal.
pub(crate) fn random_hex(length: usize) -> anyhow::Result<String> {
    let mut bytes = zeroize::Zeroizing::new(vec![0u8; length]);
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    Ok(hex(&bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
