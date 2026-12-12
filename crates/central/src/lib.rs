//! `fronde-central`: signs people in and relays their browsers' traffic to their nodes
//! (ADR 0001, ADR 0023). It runs no agent and stores no conversation. Its database is
//! `<data>/central.db`.

pub mod config;
pub mod nodes;
pub mod people;

mod node_origins;
mod oidc;
mod pages;
mod relay;
mod sessions;
mod web;

pub use sea_orm::DatabaseConnection;
pub use web::{Central, router};

use anyhow::Context;
pub(crate) use fronde_link::pairing::{hex, random_text};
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
    let node_domain = config
        .server
        .node_domain
        .as_deref()
        .map(config::node_domain)
        .transpose()?;
    if node_domain.is_some() && !config.server.secure_cookie {
        // Browsers refuse a `__Host-` cookie without `Secure`.
        anyhow::bail!(
            "set [server] secure_cookie = true: [server] node_domain needs the central and the \
             nodes on https"
        );
    }
    let oidc = config
        .oidc
        .map(|config| oidc::Oidc::new(config, node_domain.as_deref()))
        .transpose()?;
    // Held as long as the central runs: one process per data directory.
    prepare_data_directory(&config.data.dir)?;
    let running = fronde_db::running::claim(&config.data.dir, "fronde-central serve")?;
    let db = open_database(&config.data.dir).await?;
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("cannot listen on {listen}"))?;
    let address = listener.local_addr()?;
    let mut central = Central::new(db, config.server.secure_cookie);
    central.oidc = oidc;
    if let Some(domain) = node_domain {
        central = central.with_node_domain(domain);
    }
    let app = router(Arc::new(central));
    let handle = tokio::spawn(async move {
        let _running = running;
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!("the server stopped: {error}");
        }
    });
    Ok((address, handle))
}
