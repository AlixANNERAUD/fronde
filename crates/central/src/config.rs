//! The central's configuration: one strict TOML file, `central.toml`. It holds no secret.

use anyhow::Context;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub data: DataConfig,
    pub oidc: Option<OidcConfig>,
}

/// One public OpenID Connect client. The callback host is always the central's own domain.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub public_port: Option<NonZeroU16>,
    /// Additional audiences, such as a project id. The client itself remains mandatory.
    #[serde(default)]
    pub trusted_audiences: Vec<String>,
    /// Exact subject identifiers at this issuer, mapped to local names by the administrator.
    pub subjects: BTreeMap<String, String>,
}

/// `[server]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// The address the central listens on, for browsers and nodes. A reverse proxy in front of
    /// it terminates TLS.
    pub listen: SocketAddr,
    /// Mark the sign-in cookie `Secure`, and accept only https pages as the central's own. Turn
    /// it on when the central is served over https.
    #[serde(default)]
    pub secure_cookie: bool,
    /// The host name of the central, such as `central.example`. When it is set, each node has the
    /// origin `https://<node id>.<node_domain>`, and the central serves no other host. Without
    /// it, all the nodes share the origin of the central.
    #[serde(default)]
    pub node_domain: Option<String>,
}

/// The longest `node_domain`: with the identifier of a node and a dot, a host name keeps within
/// 253 characters.
const MAX_NODE_DOMAIN: usize = 253 - 37;

/// `[server] node_domain` in lowercase. Refuses anything but a host name: no scheme, port, path,
/// trailing dot or IP address.
pub fn node_domain(value: &str) -> anyhow::Result<String> {
    let domain = value.to_ascii_lowercase();
    let label = |label: &str| {
        (1..=63).contains(&label.len())
            && label
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    // A last label of digits only is an IPv4 address.
    let name = domain.len() <= MAX_NODE_DOMAIN
        && domain.split('.').all(label)
        && domain
            .rsplit('.')
            .next()
            .is_some_and(|last| !last.chars().all(|c| c.is_ascii_digit()));
    anyhow::ensure!(
        name,
        "invalid [server] node_domain {value:?}: give the host name of the central only, such as \
         \"central.example\""
    );
    Ok(domain)
}

/// `[data]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataConfig {
    /// The directory of `central.db`. A relative path is read from the directory of the file.
    pub dir: PathBuf,
}

/// Reads the configuration at `path`.
pub fn load(path: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read the configuration {}", path.display()))?;
    let mut config: Config = toml::from_str(&text)
        // A rejected setting could be a pasted client secret. Do not echo the source line.
        .map_err(|mut error: toml::de::Error| {
            error.set_input(None);
            error
        })
        .with_context(|| format!("invalid configuration {}", path.display()))?;
    if config.data.dir.is_relative() {
        let file = std::path::absolute(path)
            .with_context(|| format!("cannot resolve the path {}", path.display()))?;
        let base = file.parent().unwrap_or(Path::new("/"));
        config.data.dir = base.join(&config.data.dir).components().collect();
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_data_directory_is_read_from_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("central.toml");
        std::fs::write(
            &file,
            "[server]\nlisten = \"127.0.0.1:8485\"\n\n[data]\ndir = \"data\"\n",
        )
        .unwrap();
        let config = load(&file).unwrap();
        assert_eq!(config.data.dir, directory.path().join("data"));
        assert!(!config.server.secure_cookie);
        assert!(config.server.node_domain.is_none());
    }

    #[test]
    fn a_node_domain_is_a_host_name() {
        assert_eq!(node_domain("Central.Example").unwrap(), "central.example");
        assert_eq!(node_domain("localhost").unwrap(), "localhost");
        for value in [
            "",
            "https://central.example",
            "central.example:443",
            "central.example/",
            "central.example.",
            "*.central.example",
            "127.0.0.1",
            "::1",
            "-a.example",
            "a..example",
            &format!("{}.example", "a".repeat(64)),
        ] {
            assert!(node_domain(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn an_unknown_setting_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("central.toml");
        std::fs::write(
            &file,
            "[server]\nlisten = \"127.0.0.1:8485\"\nauth = \"none\"\n\n[data]\ndir = \"data\"\n",
        )
        .unwrap();
        let error = format!("{:#}", load(&file).unwrap_err());
        assert!(error.contains("auth"), "{error}");
    }
}
