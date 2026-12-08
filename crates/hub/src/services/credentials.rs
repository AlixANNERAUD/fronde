use anyhow::{anyhow, ensure};
use http::header::{ HeaderMap, HeaderName, HeaderValue};
use secrecy::{ExposeSecret as _, SecretString};
use std::collections::BTreeMap;

pub fn is_hop_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "proxy-connection"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
    )
}

fn allowed(name: &HeaderName) -> bool {
    !is_hop_header(name)
        && !matches!(
            name.as_str(),
            "host" | "content-length" | "accept-encoding" | "expect" | "forwarded"
        )
        && !name.as_str().starts_with("x-forwarded-")
}

fn checked_name(name: &str) -> anyhow::Result<HeaderName> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| anyhow!("Use a valid HTTP header name."))?;
    ensure!(allowed(&name), "Use a header reserved for credentials.");
    Ok(name)
}

pub fn credential_headers(secret: &SecretString) -> anyhow::Result<HeaderMap> {
    let fields: BTreeMap<String, &str> = serde_json::from_str(secret.expose_secret())
        .map_err(|_| anyhow!("The stored service credentials are unreadable. Set them again."))?;
    let mut headers = HeaderMap::new();
    for (name, value) in fields {
        let mut value = HeaderValue::from_str(value)
            .map_err(|_| anyhow!("A credential is not a valid HTTP header value. Set it again."))?;
        value.set_sensitive(true);
        headers.insert(checked_name(&name)?, value);
    }
    Ok(headers)
}
