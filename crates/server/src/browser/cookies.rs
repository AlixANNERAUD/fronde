//! Cookies exported by explicit approval in the extension.

use anyhow::Context as _;
use axum::http::HeaderValue;
use fronde_db::DatabaseConnection;
use fronde_db::secret_store::{Placed, SecretStore};
use fronde_db::services::{AllowedOrigin, browser_cookies};
use fronde_hub::origin::Origin;
use reqwest::Url;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Deserialize)]
struct Export {
    cookies: Vec<Cookie>,
}

#[derive(Deserialize, Serialize)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    secure: bool,
    host_only: bool,
    expires: Option<f64>,
}

impl Drop for Cookie {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        self.value.zeroize();
    }
}

impl Cookie {
    fn matches_origin(&self, origin: &Origin) -> bool {
        let host = origin.bare_host();
        let domain = self.domain.trim_start_matches('.');
        (!self.secure || origin.is_https())
            && (host.eq_ignore_ascii_case(domain)
                || (!self.host_only
                    && host.rsplit_once('.').is_some()
                    && host
                        .to_ascii_lowercase()
                        .strip_suffix(&domain.to_ascii_lowercase())
                        .is_some_and(|prefix| prefix.ends_with('.'))))
    }

    fn matches_path(&self, path: &str) -> bool {
        path.strip_prefix(&self.path).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with('/') || self.path.ends_with('/')
        })
    }

    fn valid(&self) -> bool {
        self.path.starts_with('/')
            && axum::http::HeaderName::from_bytes(self.name.as_bytes()).is_ok()
            && self
                .value
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
                .unwrap_or(&self.value)
                .bytes()
                .all(|byte| {
                    matches!(
                        byte, 0x21 | 0x23..=0x2b | 0x2d..=0x3a | 0x3c..=0x5b | 0x5d..=0x7e
                    )
                })
    }
}

#[derive(Serialize)]
pub(super) struct ExportSummary {
    pub cookies: usize,
    pub dropped: usize,
    pub skipped_origins: Vec<String>,
}

pub(super) async fn save(
    store: &SecretStore,
    service: &str,
    origins: Vec<AllowedOrigin>,
    value: Value,
    lifetime: Option<Duration>,
) -> anyhow::Result<ExportSummary> {
    let mut exported: Export = serde_json::from_value(value)
        .map_err(|_| anyhow::anyhow!("Export the cookies again with an up-to-date extension."))?;
    let received = exported.cookies.len();
    let now = chrono::Utc::now().timestamp() as f64;
    let session_expiry = now + 86_400.0;
    for cookie in &mut exported.cookies {
        cookie.expires = Some(cookie.expires.unwrap_or(session_expiry));
    }
    exported
        .cookies
        .retain(|cookie| cookie.valid() && cookie.expires.is_some_and(|at| at > now));
    let mut entries = Vec::new();
    let mut skipped_origins = Vec::new();
    let mut saved = vec![false; exported.cookies.len()];
    for allowed in origins {
        let origin = Origin::parse(&allowed.origin)?;
        if !origin.carries_credentials() {
            skipped_origins.push(allowed.origin);
            continue;
        }
        let matching: Vec<_> = exported
            .cookies
            .iter()
            .zip(&mut saved)
            .filter_map(|(cookie, saved)| {
                if cookie.matches_origin(&origin) {
                    *saved = true;
                    Some(cookie)
                } else {
                    None
                }
            })
            .collect();
        let sealed: SecretString = serde_json::to_string(&matching)?.into();
        entries.push((allowed, sealed));
    }
    if !entries.is_empty() {
        browser_cookies::save(store, service, &entries, lifetime).await?;
    }
    let cookies = saved.into_iter().filter(|saved| *saved).count();
    Ok(ExportSummary {
        cookies,
        dropped: received - cookies,
        skipped_origins,
    })
}

/// The `Cookie` header that the exported cookies give `url`; [`Placed::Absent`] if none was
/// exported for it, or none of them goes with this request.
pub(crate) async fn imported_header(
    database: &DatabaseConnection,
    store: Option<&SecretStore>,
    allowed: &AllowedOrigin,
    url: &Url,
) -> anyhow::Result<Placed<HeaderValue>> {
    let origin = Origin::of_url(url)?;
    if !origin.carries_credentials() || origin.to_string() != allowed.origin {
        return Ok(Placed::Absent);
    }
    let secret = match browser_cookies::load(database, store, allowed).await? {
        Placed::Kept(secret) => secret,
        Placed::Absent => return Ok(Placed::Absent),
        Placed::Expired(at) => return Ok(Placed::Expired(at)),
        Placed::Lost => return Ok(Placed::Lost),
    };
    let cookies: Vec<Cookie> = serde_json::from_str(secret.expose_secret()).map_err(|_| {
        anyhow::anyhow!("Export the cookies again. The stored cookies are invalid.")
    })?;
    Ok(cookie_header(cookies, &origin, url.path())?.map_or(Placed::Absent, Placed::Kept))
}

fn cookie_header(
    mut cookies: Vec<Cookie>,
    origin: &Origin,
    path: &str,
) -> anyhow::Result<Option<HeaderValue>> {
    let now = chrono::Utc::now().timestamp() as f64;
    cookies.retain(|cookie| {
        cookie.expires.is_some_and(|at| at > now)
            && cookie.matches_origin(origin)
            && cookie.matches_path(path)
    });
    cookies.sort_by_key(|cookie| std::cmp::Reverse(cookie.path.len()));
    if cookies.is_empty() {
        return Ok(None);
    }
    let header = zeroize::Zeroizing::new(
        cookies
            .iter()
            .map(|cookie| format!("{}={}", cookie.name, cookie.value))
            .collect::<Vec<_>>()
            .join("; "),
    );
    let mut header = HeaderValue::from_str(&header).context("Export the cookies again.")?;
    header.set_sensitive(true);
    Ok(Some(header))
}

#[cfg(test)]
pub(super) fn cookie_header_for_test(payload: &Value, address: &str) -> Option<HeaderValue> {
    let url = Url::parse(address).unwrap();
    let cookies = serde_json::from_value(payload.clone()).unwrap();
    cookie_header(cookies, &Origin::of_url(&url).unwrap(), url.path()).unwrap()
}
