//! Cookies exported by explicit approval in the extension.

use anyhow::{Context as _, ensure};
use axum::http::HeaderValue;
use fronde_db::DatabaseConnection;
use fronde_db::master_key::Backends;
use fronde_db::services::{AllowedOrigin, browser_cookies};
use fronde_hub::origin::Origin;
use reqwest::Url;
use secrecy::{ExposeSecret as _, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

pub(super) async fn save(
    database: &DatabaseConnection,
    backends: &Backends,
    service: &str,
    origins: Vec<AllowedOrigin>,
    value: Value,
) -> anyhow::Result<usize> {
    let mut exported: Export = serde_json::from_value(value)
        .map_err(|_| anyhow::anyhow!("Export the cookies again with an up-to-date extension."))?;
    let now = chrono::Utc::now().timestamp() as f64;
    let session_expiry = now + 86_400.0;
    for cookie in &mut exported.cookies {
        cookie.expires = Some(cookie.expires.unwrap_or(session_expiry));
    }
    exported
        .cookies
        .retain(|cookie| cookie.valid() && cookie.expires.is_some_and(|at| at > now));
    let mut entries = Vec::new();
    for allowed in origins {
        let origin = Origin::parse(&allowed.origin)?;
        ensure!(
            origin.carries_credentials(),
            "Use HTTPS or loopback to import cookies."
        );
        let matching: Vec<_> = exported
            .cookies
            .iter()
            .filter(|cookie| cookie.matches_origin(&origin))
            .collect();
        let sealed: SecretString = serde_json::to_string(&matching)?.into();
        entries.push((allowed, sealed));
    }
    browser_cookies::save(database, backends, service, &entries).await?;
    Ok(exported.cookies.len())
}

pub(crate) async fn imported_header(
    database: &DatabaseConnection,
    backends: Option<&Backends>,
    allowed: &AllowedOrigin,
    url: &Url,
) -> anyhow::Result<Option<HeaderValue>> {
    let origin = Origin::of_url(url)?;
    if !origin.carries_credentials() || origin.to_string() != allowed.origin {
        return Ok(None);
    }
    let Some(secret) = browser_cookies::load(database, backends, allowed).await? else {
        return Ok(None);
    };
    let cookies: Vec<Cookie> = serde_json::from_str(secret.expose_secret()).map_err(|_| {
        anyhow::anyhow!("Export the cookies again. The stored cookies are invalid.")
    })?;
    cookie_header(cookies, &origin, url.path())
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
