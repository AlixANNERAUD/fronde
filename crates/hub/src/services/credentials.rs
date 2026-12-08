use crate::origin::Origin;
use anyhow::{anyhow, ensure};
use http::header::{self, HeaderMap, HeaderName, HeaderValue};
use secrecy::{ExposeSecret as _, SecretString};
use std::collections::BTreeMap;
use url::Url;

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

fn copied_header(name: &HeaderName) -> bool {
    allowed(name)
        && !matches!(
            name.as_str(),
            "user-agent" | "priority" | "cache-control" | "pragma" | "dnt" | "via" | "x-real-ip"
        )
        && !["accept", "sec-", "content-"]
            .iter()
            .any(|prefix| name.as_str().starts_with(prefix))
}

fn checked_name(name: &str) -> anyhow::Result<HeaderName> {
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| anyhow!("Use a valid HTTP header name."))?;
    ensure!(allowed(&name), "Use a header reserved for credentials.");
    Ok(name)
}

pub(crate) fn check_token_header(header: &str) -> anyhow::Result<()> {
    checked_name(header)?;
    Ok(())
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

pub(crate) fn token(header: Option<&str>, value: &SecretString) -> anyhow::Result<SecretString> {
    let value = value.expose_secret().trim();
    ensure!(!value.is_empty(), "Enter a token.");
    let (header, value) = match header {
        Some(header) => (checked_name(header)?, value.to_owned()),
        None => (header::AUTHORIZATION, format!("Bearer {value}")),
    };
    encode(BTreeMap::from([(header.to_string(), value)]))
}

pub(crate) fn curl(command: &SecretString, origin: &Origin) -> anyhow::Result<SecretString> {
    // Chrome inserts continuations. A single-line password field can remove the line breaks
    // while leaving the backslashes and indentation.
    let command = command
        .expose_secret()
        .replace("\\\r\n", "")
        .replace("\\\n", "")
        .replace("\\  ", "  ");
    let mut words = shlex::split(&command)
        .ok_or_else(|| anyhow!("Paste a complete Copy as cURL (bash) command."))?
        .into_iter();
    ensure!(
        words.next().as_deref() == Some("curl"),
        "Paste a Copy as cURL (bash) command."
    );
    let mut fields = BTreeMap::new();
    let mut target = None;
    let mut connection_headers = Vec::new();
    while let Some(word) = words.next() {
        let (option, inline) = word.split_once('=').unwrap_or((&word, ""));
        let mut argument = || {
            if option != word {
                Ok(inline.to_owned())
            } else {
                words
                    .next()
                    .ok_or_else(|| anyhow!("Paste a complete Copy as cURL command."))
            }
        };
        match option {
            "-H" | "--header" => {
                let field = argument()?;
                let (name, value) = field
                    .split_once(':')
                    .ok_or_else(|| anyhow!("Paste cURL headers in name: value form."))?;
                let name = HeaderName::from_bytes(name.as_bytes())
                    .map_err(|_| anyhow!("Paste a command with valid HTTP header names."))?;
                if name == header::CONNECTION {
                    connection_headers.extend(
                        value
                            .split(',')
                            .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok()),
                    );
                }
                if copied_header(&name) {
                    fields.insert(name.to_string(), value.trim().to_owned());
                }
            }
            "-b" | "--cookie" => {
                let value = argument()?;
                ensure!(value.contains('='), "Paste a command with inline cookies.");
                fields.insert("cookie".to_owned(), value);
            }
            "--url" => {
                ensure!(target.is_none(), "Copy one request for the service origin.");
                target = Some(argument()?);
            }
            "-X" | "--request" | "-d" | "--data" | "--data-raw" | "--data-binary"
            | "--data-urlencode" | "--data-ascii" | "-A" | "--user-agent" | "-e" | "--referer" => {
                let value = argument()?;
                if matches!(option, "-e" | "--referer") {
                    fields.insert("referer".to_owned(), value);
                }
            }
            "--compressed" | "--globoff" | "-g" | "--http1.1" | "--http2" | "--http3"
            | "--insecure" | "-k" => {}
            _ if word.starts_with("https://") || word.starts_with("http://") => {
                ensure!(target.is_none(), "Copy one request for the service origin.");
                target = Some(word);
            }
            _ => {
                return Err(anyhow!(
                    "Use Copy as cURL (bash) in the browser's network panel."
                ));
            }
        }
    }
    for name in connection_headers {
        fields.remove(name.as_str());
    }
    let url = target
        .and_then(|target| Url::parse(&target).ok())
        .ok_or_else(|| anyhow!("Copy a request with an absolute HTTP or HTTPS URL."))?;
    ensure!(
        Origin::of_url(&url).is_ok_and(|candidate| candidate == *origin)
            && url.username().is_empty()
            && url.password().is_none(),
        "Copy a request to the origin shown on the card."
    );
    ensure!(
        fields
            .keys()
            .any(|name| !matches!(name.as_str(), "origin" | "referer")),
        "Copy an authenticated request with a cookie or authentication header."
    );
    encode(fields)
}

fn encode(fields: BTreeMap<String, String>) -> anyhow::Result<SecretString> {
    for (name, value) in &fields {
        checked_name(name)?;
        HeaderValue::from_str(value).map_err(|_| {
            anyhow!("A credential is not a valid HTTP header value. Copy it again.")
        })?;
    }
    Ok(serde_json::to_string(&fields)?.into())
}
