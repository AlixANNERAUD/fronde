//! Services and their credentials, setup cards and discovery.

mod credentials;
mod lifetime;
mod operations;
mod plan;
mod tools;

pub use operations::SCHEMA_LIMIT;
pub use plan::{CheckOwnerTurn, PLAN_TOOL, python_plan};

pub use credentials::{credential_headers, is_hop_header};
pub use lifetime::{A_DAY, A_MONTH, LifetimeChoice};
pub(crate) use tools::service_tools;

use crate::origin::{Locality, Origin, is_local, is_loopback, is_never_allowed};
use anyhow::{Context as _, ensure};
use chrono::{DateTime, Utc};
use fronde_db::DatabaseConnection;
use fronde_db::secret_store::{Placed, Retention, SecretStore};
use fronde_db::services::{self, browser_cookies};
use serde::Serialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;

const GATEWAY_FORM: &str = r#"`curl -H "Authorization: Bearer $FRONDE_HUB_TOKEN" "$FRONDE_SERVICES/<service>/<host>/<path>"`"#;

#[derive(Serialize)]
pub struct Listing {
    pub name: String,
    pub origins: Vec<String>,
    pub policy: String,
    pub via: String,
    pub description: String,
    /// What the owner gave each origin, and how long it lasts. Never a value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub credentials: Vec<StoredCredential>,
}

/// A credential that the owner gave an origin of a service.
#[derive(Serialize)]
pub struct StoredCredential {
    pub origin: String,
    pub kind: CredentialKind,
    pub status: CredentialStatus,
    /// When it ends or ended; absent for one with no end, and for one that is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    /// Held in memory only: a restart of Fronde loses it.
    pub in_memory: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    /// Headers: an API token or a copied request.
    Headers,
    BrowserCookies,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialStatus {
    Kept,
    Expired,
    /// It was held in memory, and Fronde restarted.
    Gone,
}

impl StoredCredential {
    fn of(origin: &str, kind: CredentialKind, placed: Placed<Retention>) -> Option<Self> {
        let (status, expires_at, in_memory) = match placed {
            Placed::Absent => return None,
            Placed::Kept(retention) => (
                CredentialStatus::Kept,
                retention.expires_at,
                retention.in_memory,
            ),
            Placed::Expired(at) => (CredentialStatus::Expired, Some(at), false),
            Placed::Lost => (CredentialStatus::Gone, None, false),
        };
        Some(Self {
            origin: origin.to_owned(),
            kind,
            status,
            expires_at,
            in_memory,
        })
    }

    /// How long it lasts, in words.
    pub fn lifetime(&self) -> String {
        let at = |at: DateTime<Utc>| at.format("%Y-%m-%d %H:%M:%S UTC").to_string();
        match (self.status, self.expires_at) {
            (CredentialStatus::Kept, None) => "no expiry".to_owned(),
            (CredentialStatus::Kept, Some(end)) if self.in_memory => {
                format!("expires {}, in memory only", at(end))
            }
            (CredentialStatus::Kept, Some(end)) => format!("expires {}", at(end)),
            (CredentialStatus::Expired, Some(end)) => format!("expired {}", at(end)),
            (CredentialStatus::Expired, None) => "expired".to_owned(),
            (CredentialStatus::Gone, _) => "gone since Fronde restarted".to_owned(),
        }
    }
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

/// The services, with the lifetime of their credentials. `store` holds those kept in memory.
pub async fn list(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
) -> anyhow::Result<Vec<Listing>> {
    let mut listings = Vec::new();
    for (service, origins) in services::list(db).await? {
        let mut listing = listing(service, &origins);
        for origin in &origins {
            let headers = services::credential_retention(db, store, origin).await?;
            let cookies = browser_cookies::retention(db, store, origin).await?;
            listing.credentials.extend(
                [
                    (CredentialKind::Headers, headers),
                    (CredentialKind::BrowserCookies, cookies),
                ]
                .into_iter()
                .filter_map(|(kind, placed)| StoredCredential::of(&origin.origin, kind, placed)),
            );
        }
        if !listing.credentials.is_empty() {
            let credentials: Vec<_> = listing
                .credentials
                .iter()
                .map(|credential| {
                    let what = match credential.kind {
                        CredentialKind::Headers => "credential",
                        CredentialKind::BrowserCookies => "browser cookies",
                    };
                    format!(
                        "{what} for {} ({})",
                        credential.origin,
                        credential.lifetime()
                    )
                })
                .collect();
            listing.description = format!(
                "{} Stored: {}.",
                listing.description,
                credentials.join("; ")
            );
        }
        listings.push(listing);
    }
    Ok(listings)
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
        credentials: Vec::new(),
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
