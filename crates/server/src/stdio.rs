//! Starts an upstream MCP command with a private home and a cleared environment.

use anyhow::{Context, bail};
use async_trait::async_trait;
use fronde_hub::config::{Config, UpstreamConfig, is_valid_name};
use fronde_hub::upstream::{StdioLauncher, StdioProcess};
use rmcp::transport::TokioChildProcess;
use secrecy::{ExposeSecret, SecretString};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[cfg(target_os = "linux")]
type ScopedCommand = (Command, Option<Box<dyn Send + Sync>>);

const INHERITED_ENVIRONMENT: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "REQUESTS_CA_BUNDLE",
    "NODE_EXTRA_CA_CERTS",
    "LANG",
    #[cfg(windows)]
    "SystemRoot",
    #[cfg(windows)]
    "TEMP",
    #[cfg(windows)]
    "TMP",
    #[cfg(windows)]
    "USERPROFILE",
    #[cfg(windows)]
    "APPDATA",
    #[cfg(windows)]
    "LOCALAPPDATA",
    #[cfg(windows)]
    "PATHEXT",
];

pub(super) struct Launcher {
    data: PathBuf,
    path: Option<OsString>,
    inherited_environment: Vec<(&'static str, OsString)>,
    #[cfg(target_os = "linux")]
    linux: linux::Launcher,
}

impl Launcher {
    pub(super) async fn new(config: &Config, helper: &Path) -> anyhow::Result<Self> {
        let dropped = crate::drop_env(config);
        let inherited = |name: &str| {
            if dropped
                .iter()
                .any(|variable| variable.eq_ignore_ascii_case(name))
            {
                None
            } else {
                std::env::var_os(name)
            }
        };
        let path = inherited("PATH")
            .map(|path| {
                std::env::join_paths(std::env::split_paths(&path).filter(|dir| dir.is_absolute()))
            })
            .transpose()
            .context("cannot read the command source's PATH")?;
        #[cfg(not(target_os = "linux"))]
        {
            let _ = helper;
            if uses_sandbox(config) {
                tracing::warn!("the command source sandbox is unavailable on this platform");
            }
        }
        Ok(Self {
            data: config.data.dir.clone(),
            #[cfg(target_os = "linux")]
            linux: linux::Launcher::new(config, helper, path.as_deref(), inherited).await?,
            path,
            inherited_environment: INHERITED_ENVIRONMENT
                .iter()
                .filter_map(|&name| inherited(name).map(|value| (name, value)))
                .collect(),
        })
    }
}

fn uses_sandbox(config: &Config) -> bool {
    config.sources.iter().any(|source| {
        matches!(source, fronde_hub::config::SourceConfig::Mcp(source) if source.command.is_some() && source.sandbox)
    })
}

#[async_trait]
impl StdioLauncher for Launcher {
    async fn launch(
        &self,
        cfg: &UpstreamConfig,
        environment: Vec<(String, SecretString)>,
    ) -> anyhow::Result<StdioProcess> {
        let (program, arguments) = cfg
            .command
            .as_ref()
            .and_then(|command| command.split_first())
            .context("command source needs a program")?;
        let program = if program.contains(std::path::is_separator) {
            std::path::absolute(program)?
        } else {
            PathBuf::from(program)
        };
        if !is_valid_name(&cfg.name) {
            bail!("invalid command source name");
        }
        let sources = private_child(&self.data.canonicalize()?, "sources")?;
        let directory = private_child(&sources, &cfg.name)?;
        let home = private_child(&directory, "home")?;

        let mut command = Command::new(&program);
        command.env_clear();
        #[cfg(target_os = "linux")]
        let (mut command, scope, uses_helper) = match self.linux.command(
            cfg,
            &program,
            &home,
            self.path.as_deref(),
            environment.iter().map(|(name, _)| name.clone()).collect(),
        )? {
            Some((command, scope)) => (command, scope, true),
            None => (command, None, false),
        };
        #[cfg(not(target_os = "linux"))]
        let scope = None;

        command
            .args(arguments)
            .current_dir(&home)
            .envs(self.inherited_environment.iter().cloned())
            .env("HOME", &home)
            .env("TMPDIR", &home)
            .kill_on_drop(true);
        if let Some(path) = &self.path {
            command.env("PATH", path);
        }
        for (name, value) in environment {
            #[cfg(target_os = "linux")]
            let name = if uses_helper {
                format!("{}{name}", fronde_agent::confine::CHILD_ENV_PREFIX)
            } else {
                name
            };
            command.env(name, value.expose_secret());
        }

        let transport =
            TokioChildProcess::new(command).context("cannot start the command source")?;
        Ok(StdioProcess { transport, scope })
    }
}

/// Keep each parent of a source's writable directory outside that source's write grants.
fn private_child(parent: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = parent.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => bail!(
            "{} must be a directory without a symbolic link",
            path.display()
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fronde_fs::create_dir_all(&path)?;
        }
        Err(error) => return Err(error.into()),
    }
    fronde_fs::tighten_dir(&path)?;
    Ok(path)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use fronde_agent::confine::{
        GrantRequest, Policy, SUBCOMMAND, SYSTEM_READ, Sandbox, Support, grants,
    };
    use fronde_agent::provider::Install;
    use fronde_agent::scope::{MANAGER_ENV, Scope};
    use sha2::{Digest, Sha256};
    use std::ffi::OsStr;

    const SLICE: &str = "fronde-sources.slice";
    const DEFAULT_PORTS: &[u16] = &[443];

    pub(super) struct Launcher {
        helper: PathBuf,
        sandbox: bool,
        protected: Vec<PathBuf>,
        manager_env: Vec<(&'static str, OsString)>,
        scope: Option<Scope>,
    }

    impl Launcher {
        pub(super) async fn new(
            config: &Config,
            helper: &Path,
            path: Option<&OsStr>,
            inherited: impl Fn(&str) -> Option<OsString>,
        ) -> anyhow::Result<Self> {
            let support = Support::probe();
            if uses_sandbox(config) {
                if !support.ready() {
                    tracing::warn!(
                        "the command source sandbox needs Landlock and seccomp; command sources run unconfined"
                    );
                } else if !support.tcp_ports() {
                    tracing::warn!(
                        "Landlock cannot restrict command sources' TCP ports on this kernel"
                    );
                }
            }
            let digest = Sha256::digest(config.data.dir.as_os_str().as_encoded_bytes());
            let hex: String = digest[..4]
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let limits = crate::agent_limits(config);
            let mut scope = (!limits.is_none())
                .then(|| Scope::find(path, format!("fronde-source-{hex}"), limits))
                .flatten();
            if let Some(candidate) = &scope {
                candidate.stop_leftovers().await;
                if let Err(error) = candidate.probe_in_slice(SLICE).await {
                    tracing::warn!("command sources run without systemd scopes: {error}");
                    scope = None;
                }
            }
            Ok(Self {
                helper: std::path::absolute(helper)?,
                sandbox: support.ready(),
                protected: crate::protected_paths(config),
                manager_env: MANAGER_ENV
                    .into_iter()
                    .filter_map(|name| inherited(name).map(|value| (name, value)))
                    .collect(),
                scope,
            })
        }

        pub(super) fn command(
            &self,
            cfg: &UpstreamConfig,
            program: &Path,
            home: &Path,
            path: Option<&OsStr>,
            child_env: Vec<String>,
        ) -> anyhow::Result<Option<ScopedCommand>> {
            let confine = cfg.sandbox && self.sandbox;
            if !confine && self.scope.is_none() {
                return Ok(None);
            }
            let sandbox = confine
                .then(|| Self::sandbox(cfg, program, home, path, &self.protected))
                .transpose()?;
            let policy = Policy {
                cwd: home.to_path_buf(),
                keep_env: ["PATH", "HOME", "TMPDIR"]
                    .into_iter()
                    .chain(INHERITED_ENVIRONMENT.iter().copied())
                    .map(str::to_owned)
                    .collect(),
                drop_env: Vec::new(),
                child_env,
                sandbox,
            };
            let (mut command, guard) = if let Some(scope) = &self.scope {
                let unit = scope.new_unit_named(&cfg.name);
                let mut command = Command::new(&scope.run);
                command
                    .env_clear()
                    .envs(self.manager_env.iter().cloned())
                    .args(scope.args_in_slice(Some(&unit), SLICE))
                    .arg(&self.helper);
                (
                    command,
                    Some(Box::new(scope.stop_on_drop(unit)) as Box<dyn Send + Sync>),
                )
            } else {
                let mut command = Command::new(&self.helper);
                command.env_clear();
                (command, None)
            };
            command
                .args([SUBCOMMAND, "--policy", &policy.to_arg(), "--"])
                .arg(program);
            Ok(Some((command, guard)))
        }

        fn sandbox(
            cfg: &UpstreamConfig,
            program: &Path,
            home: &Path,
            path: Option<&OsStr>,
            protected: &[PathBuf],
        ) -> anyhow::Result<Sandbox> {
            let grants = grants(&GrantRequest {
                system: &SYSTEM_READ.map(PathBuf::from),
                path,
                program: program.to_str().context("command path must be UTF-8")?,
                install: Install::NodeModules,
                extra: &[],
                write: &[home.to_path_buf()],
                protected,
                homes: &fronde_agent::confine::owner_homes(),
            })?;
            for warning in grants.skipped {
                tracing::warn!("{}: {warning}", cfg.name);
            }
            Ok(Sandbox {
                bind_ephemeral_ports: false,
                bind_ports: Vec::new(),
                read: grants.read,
                write: grants.write,
                connect_ports: cfg
                    .connect_ports
                    .as_deref()
                    .unwrap_or(DEFAULT_PORTS)
                    .to_vec(),
                pinned_read: Vec::new(),
                pinned_write: Vec::new(),
            })
        }
    }
}
