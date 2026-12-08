//! Services and their credentials, setup cards and discovery.

mod credentials;
mod operations;
mod tools;

pub use operations::SCHEMA_LIMIT;

pub use credentials::{credential_headers, is_hop_header};
pub(crate) use tools::service_tools;

use crate::origin::{Locality, Origin, is_local, is_loopback, is_never_allowed};
use anyhow::{Context as _, ensure};
use fronde_db::DatabaseConnection;
use fronde_db::services;
use serde::Serialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;

const GATEWAY_FORM: &str = r#"`curl -H "Authorization: Bearer $FRONDE_HUB_TOKEN" "$FRONDE_SERVICES/<service>/<host>/<path>"`"#;
pub const BROWSER_REQUIRED: &str = "The browser extension is not connected. Use a direct service or connect the extension when it is available.";

#[derive(Serialize)]
pub(crate) struct Listing {
    pub name: String,
    pub origins: Vec<String>,
    pub policy: String,
    pub via: String,
    pub description: String,
}

impl Listing {
    pub fn matches(&self, need: &str) -> bool {
        let terms = |character: char| !character.is_alphanumeric();
        need.split(terms)
            .filter(|word| !word.is_empty() && !matches!(*word, "http" | "https"))
            .any(|word| {
                self.name.split(terms).any(|part| part == word)
                    || self
                        .origins
                        .iter()
                        .any(|origin| origin.split(terms).any(|part| part == word))
            })
    }
}

pub(crate) async fn list(db: &DatabaseConnection) -> anyhow::Result<Vec<Listing>> {
    Ok(services::list(db)
        .await?
        .into_iter()
        .map(|(service, origins)| listing(service, &origins))
        .collect())
}

fn listing(service: services::Service, origins: &[services::AllowedOrigin]) -> Listing {
    let origins: Vec<_> = origins.iter().map(|origin| origin.origin.clone()).collect();
    let description = format!(
        "Service for {}. Policy: {}. Connection: {}. Use {}.",
        origins.join(", "),
        service.policy,
        service.via,
        GATEWAY_FORM
    );
    Listing {
        name: service.name,
        origins,
        policy: service.policy,
        via: service.via,
        description,
    }
}

pub(crate) async fn search(
    db: &DatabaseConnection,
    need: &str,
    limit: usize,
) -> anyhow::Result<Vec<Value>> {
    let need = need.to_lowercase();
    let (listings, origins): (Vec<_>, Vec<_>) = services::list(db)
        .await?
        .into_iter()
        .map(|(service, origins)| (listing(service, &origins), origins))
        .unzip();
    let origins: Vec<_> = origins.into_iter().flatten().collect();
    let mut matches = operations::search(&origins, &need, limit)?;
    matches.extend(
        listings
            .into_iter()
            .filter(|service| service.matches(&need))
            .map(|service| json!({"service": service.name, "description": service.description})),
    );
    Ok(matches)
}

/// Resolve once and give the HTTP client only addresses that this origin may reach.
pub async fn direct_client(
    origin: &Origin,
    has_credentials: bool,
) -> anyhow::Result<reqwest::Client> {
    ensure!(
        origin.is_https() || origin.locality() != Locality::Public,
        "Use HTTPS for a public origin."
    );
    ensure!(
        !has_credentials || origin.carries_credentials(),
        "Use HTTPS to send credentials off this machine."
    );
    let host = origin.bare_host();
    let addresses: Vec<_> = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::net::lookup_host((host.as_str(), origin.port())),
    )
    .await??
    .collect();
    ensure!(!addresses.is_empty(), "The origin has no addresses.");
    ensure!(
        !addresses
            .iter()
            .any(|address| is_never_allowed(address.ip())),
        "The origin resolves to a link-local or metadata address."
    );
    let permits = |address: &SocketAddr| match origin.locality() {
        Locality::Loopback => is_loopback(address.ip()),
        Locality::Local => is_local(address.ip()),
        Locality::Public => !is_local(address.ip()),
    };
    ensure!(
        addresses.iter().all(permits),
        "The origin resolves outside its permitted network."
    );
    // Keep the response body and its encoding headers in sync.
    let mut builder = reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_zstd()
        .no_deflate()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(60));
    if let Some(domain) = origin.domain() {
        builder = builder.resolve_to_addrs(domain, &addresses);
    }
    builder.build().context("Cannot create the service client.")
}
