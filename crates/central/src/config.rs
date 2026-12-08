//! The central's configuration: one strict TOML file, `central.toml`. It holds no secret.

use anyhow::Context;
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub data: DataConfig,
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
