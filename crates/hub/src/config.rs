//! Configuration: one strict TOML file, secrets referenced by file or environment variable.

use crate::opencode;
use crate::origin::{Locality, Origin};
use anyhow::{Context, bail};
use secrecy::SecretString;
use secrecy::zeroize::Zeroize;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use url::Url;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub server: ServerConfig,
    pub data: DataConfig,
    #[serde(default)]
    pub memory: MemoryConfig,
    /// Where tools come from besides the hub's own: upstream MCP servers and components.
    #[serde(default)]
    pub sources: Vec<SourceConfig>,
    /// The chat page; without it the server is only the hub.
    pub web: Option<WebConfig>,
    #[serde(default)]
    pub agent: AgentConfig,
    /// How many agents run at once, and how long an idle one is kept.
    #[serde(default)]
    pub threads: ThreadsConfig,
    /// How long a scheduled run can wait on a card.
    #[serde(default)]
    pub schedules: SchedulesConfig,
    /// The `code_run_python` tool; without it there is none.
    pub python: Option<PythonConfig>,
    /// What the node offers to the browser extension.
    #[serde(default)]
    pub browser: BrowserConfig,
    /// Where the master key of the stored secrets is kept.
    #[serde(default)]
    pub secrets: SecretsConfig,
    /// The provider accounts agents sign in with, by name. Left out, the legacy form stands for
    /// one account: see [`Config::accounts`].
    #[serde(default)]
    pub accounts: BTreeMap<String, AccountConfig>,
    /// The central this node connects to, as an earlier `fronde link` wrote it. [`Config::links`]
    /// reads it as a link.
    pub central: Option<CentralConfig>,
    /// The centrals and the nodes this node links to, by name; `fronde link` writes them.
    #[serde(default)]
    pub links: BTreeMap<String, LinkConfig>,
    /// The file this configuration was read from, absolute; [`load`] sets it.
    #[serde(skip)]
    path: Option<PathBuf>,
    /// The sign-in variables ([`sign_in_vars`]) Fronde's environment held when [`load`] read
    /// the file: the legacy form's account reads `CLAUDE_CODE_OAUTH_TOKEN`, and with
    /// `[accounts]` each must be an account's (see [`Config::check_inherited`]).
    #[serde(skip)]
    inherited: Vec<String>,
}

impl Config {
    /// The file this configuration was read from, when [`load`] read it.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Every `{ env = "…" }` secret's variable: Fronde reads them from its own environment, and
    /// the agent's never holds them.
    pub fn secret_env_names(&self) -> Vec<String> {
        self.secrets()
            .filter_map(|secret| match secret {
                Secret::Env { env } => Some(env.clone()),
                _ => None,
            })
            .collect()
    }

    /// Every `{ file = "…" }` secret's file, the master key file included.
    pub fn secret_files(&self) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = self
            .secrets()
            .filter_map(|secret| match secret {
                Secret::File { file } => Some(file.clone()),
                _ => None,
            })
            .collect();
        files.extend(self.secrets.master_key_file.clone());
        files
    }

    fn secrets(&self) -> impl Iterator<Item = &Secret> {
        let sources = self.sources.iter().flat_map(|source| -> Vec<&Secret> {
            match source {
                SourceConfig::Mcp(m) => m.token.iter().chain(m.env.values()).collect(),
                SourceConfig::Component(c) => c
                    .credentials
                    .iter()
                    .flat_map(|credential| {
                        credential
                            .basic
                            .as_ref()
                            .map(|b| &b.password)
                            .into_iter()
                            .chain(credential.bearer.as_ref())
                    })
                    .collect(),
            }
        });
        // The legacy form's inherited variable is not listed: the file does not name it, and the
        // agent's environment keeps it from Fronde's.
        let accounts = self
            .accounts
            .values()
            .flat_map(|account| account.oauth_token.iter().chain(account.api_keys.values()));
        std::iter::once(&self.server.token)
            .chain(self.web.as_ref().and_then(|web| web.password.as_ref()))
            .chain(self.secrets.master_key.as_ref())
            .chain(self.agent.oauth_token.as_ref())
            .chain(self.central.as_ref().map(|central| &central.token))
            .chain(self.links.values().map(|link| &link.token))
            .chain(accounts)
            .chain(sources)
    }

    /// The values of the secrets the configuration names in a file or a variable, those that
    /// read now: to keep them out of a log.
    pub fn configured_secrets(&self) -> Vec<SecretString> {
        self.secrets()
            .filter(|secret| !matches!(secret, Secret::Stored { .. }))
            .filter_map(|secret| secret.resolve().ok())
            .collect()
    }

    /// Every link of this node: each `[links.<name>]`, and `[central]` as the link
    /// [`CENTRAL_LINK`], by name.
    pub fn links(&self) -> Vec<Link> {
        let central = self.central.as_ref().map(|central| Link {
            name: CENTRAL_LINK.to_owned(),
            routes: vec![central.url.clone()],
            token: central.token.clone(),
            central_table: true,
        });
        let mut links: Vec<Link> = self
            .links
            .iter()
            .map(|(name, link)| Link {
                name: name.clone(),
                routes: link.routes.clone(),
                token: link.token.clone(),
                central_table: false,
            })
            .chain(central)
            .collect();
        links.sort_by(|a, b| a.name.cmp(&b.name));
        links
    }

    /// `[web]` asks for a password of its own, or turns signing in off on a loopback address
    /// only.
    pub fn check_web(&self) -> anyhow::Result<()> {
        let Some(web) = &self.web else {
            return Ok(());
        };
        let listen = self.server.listen;
        if let Some(password) = &web.password
            && SecretPlace::of(password) == SecretPlace::of(&self.server.token)
        {
            bail!(
                "[web] password and server.token both read {}: whoever holds the token, such as \
                 an MCP client, could sign in and answer cards; give [web] password a secret of \
                 its own",
                secret_place(password)
            );
        }
        match (web.auth, &web.password) {
            (None, None) => bail!(
                "[web] has no password: set [web] password = {{ file = \"…\" }} or {{ env = \"…\" }}, \
                 or auth = \"none\" when [server] listen is a loopback address"
            ),
            (Some(WebAuthentication::Disabled), Some(_)) => {
                bail!("[web] auth = \"none\" and password are both set: remove one")
            }
            (Some(WebAuthentication::Disabled), None) if !listen.ip().is_loopback() => bail!(
                "[web] auth = \"none\" is only for a loopback [server] listen address, such as \
                 127.0.0.1:8484: {listen} may be reached from the network; set [web] password"
            ),
            _ => Ok(()),
        }
    }

    /// The provider accounts agents sign in with: the `[accounts]` declared, or else the one
    /// account the legacy form stands for, named [`LEGACY_ACCOUNT`], on Claude, reading
    /// `[agent] oauth_token`, else `CLAUDE_CODE_OAUTH_TOKEN` when Fronde's environment held it
    /// at load, else no token (the agent starts unsigned). Only that implicit account may lack a
    /// token. The file is never rewritten.
    pub fn accounts(&self) -> Vec<Account> {
        if !self.accounts.is_empty() {
            return self
                .accounts
                .iter()
                .map(|(name, account)| Account {
                    name: name.clone(),
                    provider: account.provider.clone(),
                    // The only account of a provider is its default without the key.
                    default: account.default
                        || self
                            .accounts
                            .values()
                            .filter(|other| other.provider == account.provider)
                            .count()
                            == 1,
                    token: account.oauth_token.clone(),
                    api_keys: account.api_keys.clone(),
                    sign_in: account.sign_in.clone(),
                    model: account.model.clone(),
                    form: AccountForm::Declared,
                })
                .collect();
        }
        let (token, form) = match &self.agent.oauth_token {
            Some(token) => (Some(token.clone()), AccountForm::AgentToken),
            None if self.inherited.iter().any(|name| name == INHERITED_SIGN_IN) => (
                Some(Secret::Env {
                    env: INHERITED_SIGN_IN.to_owned(),
                }),
                AccountForm::Inherited,
            ),
            None => (None, AccountForm::Unsigned),
        };
        vec![Account {
            name: LEGACY_ACCOUNT.to_owned(),
            provider: "claude".to_owned(),
            default: true,
            token,
            api_keys: BTreeMap::new(),
            sign_in: Vec::new(),
            model: None,
            form,
        }]
    }

    /// With `[accounts]`, refuses a sign-in variable in Fronde's environment that no account
    /// names: each agent signs in with its own account's token and nothing else, so a token
    /// Fronde inherited would belong to nobody. Says which variable, never its value. `serve`
    /// and `fronde check` call it.
    pub fn check_inherited(&self) -> anyhow::Result<()> {
        if self.accounts.is_empty() {
            return Ok(());
        }
        for name in &self.inherited {
            let named = self.accounts.values().any(
                |account| matches!(&account.oauth_token, Some(Secret::Env { env }) if env == name),
            );
            if !named {
                bail!(
                    "Fronde's environment holds {name}, which signs an agent in, and no \
                     [accounts.<name>] names it: unset it before starting Fronde, or name it as \
                     its account's oauth_token = {{ env = \"{name}\" }}"
                );
            }
        }
        Ok(())
    }

    /// The master key file, which [`load`] always sets: `[secrets] master_key`, or `master.key`
    /// beside the configuration file, out of the data directory, so that a backup of the data
    /// directory does not hold the key with the secrets it opens.
    /// A configuration parsed without [`load`] has only the file it names, as written.
    pub fn master_key_file(&self) -> anyhow::Result<&Path> {
        match (&self.secrets.master_key_file, &self.secrets.master_key) {
            (Some(file), _) | (None, Some(Secret::File { file })) => Ok(file),
            _ => bail!(
                "no master key file: this configuration was not read by config::load; set \
                 [secrets] master_key = {{ file = \"…\" }}"
            ),
        }
    }

    /// Where the master key may be kept, as `[secrets]` says: the backend, the key file, the
    /// service's systemd credentials and the platform's keychain for this data directory.
    pub fn master_key_backends(&self) -> anyhow::Result<fronde_db::master_key::Backends> {
        use fronde_db::master_key::{Backend, Backends, Choice, Keychain};
        let choice = match self.secrets.backend {
            KeyBackend::Auto => Choice::Auto,
            KeyBackend::Systemd => Choice::Only(Backend::Systemd),
            KeyBackend::Keychain => Choice::Only(Backend::Keychain),
            KeyBackend::File => Choice::Only(Backend::File),
        };
        let keychain = match &self.secrets.keychain {
            Some(keychain) => keychain.clone(),
            None => Keychain::platform(&self.data.dir),
        };
        Ok(Backends::new(
            choice,
            self.master_key_file()?.to_path_buf(),
            self.secrets.credentials_dir.clone(),
            keychain,
        ))
    }
}

/// Test hooks, behind the `testing` feature that only dev-dependencies enable.
#[cfg(feature = "testing")]
impl Config {
    /// Read the legacy form as if Fronde's environment held `CLAUDE_CODE_OAUTH_TOKEN`, or not.
    pub fn set_inherited_sign_in(&mut self, inherited: bool) {
        self.inherited.retain(|name| name != INHERITED_SIGN_IN);
        if inherited {
            self.inherited.push(INHERITED_SIGN_IN.to_owned());
        }
    }
}

/// `[accounts.<name>]`: a subscription of one provider.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountConfig {
    /// One of [`PROVIDERS`].
    pub provider: String,
    /// The account threads of its provider run on, unless one is picked for a thread. Needed
    /// when a provider has several accounts; the only account of a provider is its default
    /// whatever this says.
    #[serde(default)]
    pub default: bool,
    /// The token `claude setup-token` printed; a stored one is stored for [`CLAUDE_ORIGIN`].
    /// Required for Claude. Codex and Antigravity use `fronde account login`.
    pub oauth_token: Option<Secret>,
    /// OpenCode only: the API key of each model provider, by OpenCode's id; a stored one is
    /// stored for [`crate::opencode::ORIGIN`].
    #[serde(default)]
    pub api_keys: BTreeMap<String, Secret>,
    /// OpenCode only: the model providers that OpenCode signs in itself
    /// ([`crate::opencode::SIGN_INS`]).
    #[serde(default)]
    pub sign_in: Vec<String>,
    /// OpenCode only: the model of the account's threads that name none, `provider/model`.
    pub model: Option<String>,
}

/// The name of the one account the legacy form stands for.
pub const LEGACY_ACCOUNT: &str = "claude";

/// The provider of the legacy form's account, and the only one whose accounts take a token.
pub const LEGACY_PROVIDER: &str = "claude";

/// The variable the legacy form's account reads when Fronde inherits it (the Docker how-to).
pub const INHERITED_SIGN_IN: &str = "CLAUDE_CODE_OAUTH_TOKEN";

/// A provider account, as [`Config::accounts`] reads it.
#[derive(Debug, Clone)]
pub struct Account {
    pub name: String,
    pub provider: String,
    /// Whether it is its provider's default.
    pub default: bool,
    /// Where its token comes from. Codex and Antigravity keep credentials in account files.
    pub token: Option<Secret>,
    /// An OpenCode account's API keys, sign-ins and default model.
    pub api_keys: BTreeMap<String, Secret>,
    pub sign_in: Vec<String>,
    pub model: Option<String>,
    /// Which part of the file it was read from.
    pub form: AccountForm,
}

/// Where an [`Account`] was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountForm {
    /// An `[accounts.<name>]` section.
    Declared,
    /// The legacy form's `[agent] oauth_token`.
    AgentToken,
    /// The legacy form, with `CLAUDE_CODE_OAUTH_TOKEN` in Fronde's environment.
    Inherited,
    /// The legacy form without a token: the agent starts unsigned.
    Unsigned,
}

/// The variables a provider's agent signs in with, which `[agent] env` never sets: only an
/// account's token signs an agent in. `fronde_agent::provider::Provider::sign_in_vars` lists the
/// same, which a test of the server pins.
pub fn sign_in_vars(provider: &str) -> &'static [&'static str] {
    match provider {
        "claude" => &[
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "AWS_BEARER_TOKEN_BEDROCK",
        ],
        "codex" => &["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"],
        "agy" => &[
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
        ],
        // OpenCode's keys come from its account only: `enabled_providers` in its configuration.
        _ => &[],
    }
}

/// The prefixes of the variables that choose where and how a provider's agent signs in (its
/// API's address, another cloud): `[agent] env` sets none, and an agent inherits none.
/// `fronde_agent::provider::Provider::sign_in_prefixes` lists the same.
pub fn sign_in_prefixes(provider: &str) -> &'static [&'static str] {
    match provider {
        "claude" => &[
            "ANTHROPIC_",
            "CLAUDE_CODE_USE_",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_OAUTH_",
            "CLAUDE_CODE_API_KEY_",
            "CLAUDE_CODE_CLIENT_",
        ],
        "agy" => &[
            "GEMINI_",
            "GOOGLE_",
            "AGY_",
            "ANTIGRAVITY_",
            "JETSKI_",
            "CLOUDSDK_",
            "CLOUD_CODE_",
        ],
        // Fronde sets CODEX_HOME itself: an exact name it sets wins over a dropped prefix.
        "codex" => &[
            "OPENAI_",
            "CODEX_",
            "DEFAULT_AUTH_REQUEST",
            "MODEL_PROVIDER",
            "APP_SERVER_LOGS",
        ],
        "opencode" => &["OPENCODE_"],
        _ => &[],
    }
}

/// The provider whose agent's sign-in the variable `name` is, or decides: see
/// [`sign_in_vars`] and [`sign_in_prefixes`].
pub fn signs_in(name: &str) -> Option<&'static str> {
    #[cfg(windows)]
    let name = &*name.to_ascii_uppercase();
    PROVIDERS.into_iter().find(|provider| {
        sign_in_vars(provider).contains(&name)
            || sign_in_prefixes(provider)
                .iter()
                .any(|prefix| name.starts_with(prefix))
    })
}

/// The providers whose accounts sign in with a token from the configuration, which no source
/// may get. A Codex account's sign-in is a file in its Codex home, never a variable: a server
/// may use `OPENAI_*` or `CODEX_*` variables for its own API.
const TOKEN_PROVIDERS: [&str; 1] = [LEGACY_PROVIDER];

/// [`signs_in`], for the providers of [`TOKEN_PROVIDERS`] only: what a source may not name.
fn names_account_token(name: &str) -> Option<&'static str> {
    signs_in(name).filter(|provider| TOKEN_PROVIDERS.contains(provider))
}

/// The sign-in variable `arg` assigns, `NAME=` anywhere in it (`env NAME=…`, `--env=NAME=…`,
/// `-eNAME=…`, `sh -c 'export NAME=…'`), with its provider. A guard against a mistake in the
/// configuration, not a boundary: a command can always build a name Fronde does not see.
fn sets_sign_in(arg: &str) -> Option<(String, &'static str)> {
    for provider in TOKEN_PROVIDERS {
        for name in sign_in_vars(provider) {
            if arg
                .match_indices(name)
                .any(|(at, _)| arg[at + name.len()..].starts_with('='))
            {
                return Some(((*name).to_owned(), provider));
            }
        }
        for prefix in sign_in_prefixes(provider) {
            for (at, _) in arg.match_indices(prefix) {
                let rest = &arg[at + prefix.len()..];
                let tail = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(rest.len());
                if rest[tail..].starts_with('=') {
                    return Some((format!("{prefix}{}", &rest[..tail]), provider));
                }
            }
        }
    }
    None
}

/// `[browser]`: what the node offers to the browser extension.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserConfig {
    /// The signed Firefox package (`.xpi`) that the node serves.
    pub firefox_package: Option<PathBuf>,
}

/// `[secrets]`: where the master key that seals stored secrets is kept.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretsConfig {
    /// Which backend holds the key; `auto` by default.
    #[serde(default)]
    pub backend: KeyBackend,
    /// The file backend's key file. `{ file = "…" }` only: never `{ env }`, which every process
    /// Fronde starts outside the agent's helper inherits, nor `{ stored }`.
    master_key: Option<Secret>,
    /// The key file, read from the configuration's directory when relative; [`load`] sets it.
    #[serde(skip)]
    master_key_file: Option<PathBuf>,
    /// `$CREDENTIALS_DIRECTORY`, where systemd puts the service's credentials; [`load`] reads it.
    #[serde(skip)]
    credentials_dir: Option<PathBuf>,
    /// The keychain to use instead of the platform's: tests set a fake one.
    #[serde(skip)]
    keychain: Option<fronde_db::master_key::Keychain>,
}

impl SecretsConfig {
    /// `$CREDENTIALS_DIRECTORY`, when systemd set it.
    pub fn credentials_dir(&self) -> Option<&Path> {
        self.credentials_dir.as_deref()
    }
}

/// Test hooks, behind the `testing` feature that only dev-dependencies enable.
#[cfg(feature = "testing")]
impl SecretsConfig {
    /// Read systemd credentials from `dir` instead of `$CREDENTIALS_DIRECTORY`.
    pub fn set_credentials_dir(&mut self, dir: Option<PathBuf>) {
        self.credentials_dir = dir;
    }

    /// Use `keychain` instead of the platform's.
    pub fn set_keychain(&mut self, keychain: fronde_db::master_key::Keychain) {
        self.keychain = Some(keychain);
    }
}

/// `[secrets] backend`: where the master key is kept.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeyBackend {
    /// For the first key, a systemd credential if the service has one, else the keychain if it
    /// answers, else a file; then always the one that got it.
    #[default]
    Auto,
    Systemd,
    Keychain,
    File,
}

/// `[python]`: where the Python runtime is, as `mise run python` lays it out.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PythonConfig {
    /// Holds `python.wasm` and `lib/`; the image has it at `/app/python`.
    pub dir: PathBuf,
}

/// The name of the source that serves `code_run_python`.
pub const PYTHON_SOURCE: &str = "python";

/// `[web] auth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum WebAuthentication {
    /// `"none"`: no sign-in.
    #[serde(rename = "none")]
    Disabled,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebConfig {
    /// The password the chat asks for; required unless `auth` turns signing in off.
    pub password: Option<Secret>,
    /// `"none"` turns signing in off, on a loopback `[server] listen` address only.
    pub auth: Option<WebAuthentication>,
    /// Mark the session cookie `Secure`; turn on when the page is served over https.
    #[serde(default)]
    pub secure_cookie: bool,
    /// What the web interface shows the user.
    #[serde(default)]
    pub mode: WebMode,
    /// The most bytes one file sent with a chat message may have.
    #[serde(
        default = "default_attachment_size",
        deserialize_with = "attachment_size"
    )]
    pub attachment_size: u64,
}

/// `[web] attachment_size` when it is not set.
const DEFAULT_ATTACHMENT_SIZE: u64 = 20 << 20;

fn default_attachment_size() -> u64 {
    DEFAULT_ATTACHMENT_SIZE
}

fn attachment_size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    size_limit(d, "attachment_size")?.ok_or_else(|| {
        serde::de::Error::custom("attachment_size: give a size such as \"20M\": it cannot be none")
    })
}

/// `[web] mode`: which parts of the web interface show. It changes nothing in what Fronde does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebMode {
    #[default]
    Developer,
    /// One conversation and its cards, for a person who does not develop software.
    Simple,
}

/// `[central]`: the central this node connects to (ADR 0023). The node opens a WebSocket to
/// it and serves its chat to its owner through it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentralConfig {
    /// The central's address, such as `https://central.example`.
    pub url: Url,
    /// The node's token. `fronde link` stores it as `{ stored = "central" }`, for the central's
    /// origin.
    pub token: Secret,
}

/// The link that `[central]` stands for, and the stored name of its token.
pub const CENTRAL_LINK: &str = "central";

/// `[links.<name>]`: a central or a node that this node links to (ADR 0025). The node opens a
/// WebSocket to it and serves its chat to its owner through it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkConfig {
    /// The addresses of the target, in the owner's order: the node uses the first that answers.
    pub routes: Vec<Url>,
    /// The node's token for the target. `fronde link` stores it under the name of the link.
    pub token: Secret,
}

/// One link of the node: [`Config::links`].
#[derive(Debug, Clone)]
pub struct Link {
    pub name: String,
    pub routes: Vec<Url>,
    pub token: Secret,
    /// Written as `[central]`: its stored token is bound to the central's origin.
    pub central_table: bool,
}

/// The origin of the route `address`: `https`, or plain `http` to this machine only
/// (`127.0.0.0/8`, `::1` or `localhost`), with no path. The route carries the node token and the
/// owner's chat, so no network may read it.
pub fn route_origin(address: &str) -> anyhow::Result<Origin> {
    let origin = Origin::parse(address)
        .context("give an address with no path, such as https://fronde.example.org")?;
    if !origin.carries_credentials() {
        bail!("{origin}: use https, or plain http for this machine only (localhost or 127.0.0.1)");
    }
    Ok(origin)
}

/// The coding agent Fronde talks to over ACP.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentConfig {
    pub command: Vec<String>,
    /// Variables the agent gets besides the few it keeps from Fronde's environment.
    pub env: BTreeMap<String, String>,
    /// Confine the agent with Landlock; it does not start where the kernel cannot. `false` runs
    /// it unconfined, with a warning at each start.
    pub sandbox: bool,
    /// More directories the confined agent may read and run programs from.
    pub read: Vec<PathBuf>,
    /// The token `claude setup-token` printed, given to the agent as `CLAUDE_CODE_OAUTH_TOKEN`
    /// and read again at each start. A stored one must be stored for [`CLAUDE_ORIGIN`].
    pub oauth_token: Option<Secret>,
    /// The caps of the agent's systemd scope, when a systemd user manager runs it.
    pub limits: AgentLimits,
}

/// `[agent.limits]`: what each agent's systemd scope caps, and the slice of all of them; `None`
/// (`"none"`) for no cap of Fronde's. Without a systemd user manager there is no scope, and these
/// do not apply.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AgentLimits {
    /// Bytes of memory of each agent (`MemoryMax`; `MemoryHigh` is three quarters of it).
    #[serde(deserialize_with = "memory_limit")]
    pub memory: Option<u64>,
    /// Bytes of memory of every agent together: `MemoryMax` of `fronde-agents.slice`, with
    /// `MemoryHigh` at three quarters of it.
    #[serde(deserialize_with = "total_memory_limit")]
    pub total_memory: Option<u64>,
    /// CPUs' worth of time (`CPUQuota`, 100 % per CPU).
    #[serde(deserialize_with = "cpus_limit")]
    pub cpus: Option<f64>,
    /// Processes and threads (`TasksMax`).
    #[serde(deserialize_with = "tasks_limit")]
    pub tasks: Option<u64>,
}

impl Default for AgentLimits {
    fn default() -> Self {
        Self {
            memory: Some(2 << 30),
            total_memory: Some(4 << 30),
            cpus: Some(2.0),
            tasks: Some(512),
        }
    }
}

/// `[threads]`: how many agent processes run at once, how long an idle one is kept, and how far
/// sub-agents may go. The limits on sub-agents bound what an agent, a prompt-injected one
/// included, may spend of the subscription's quota in the background: `reserve` keeps a share of
/// each subscription window for the owner, read from the provider's usage readings, and the
/// daily counts apply only when no reading decides.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ThreadsConfig {
    /// Agent processes running at once, the main thread's included; at least 1.
    #[serde(deserialize_with = "max_running")]
    pub max_running: usize,
    /// How long an agent waits for a message once its turn ended before it is stopped; its
    /// session resumes on the next message.
    #[serde(deserialize_with = "idle_stop")]
    pub idle_stop: std::time::Duration,
    /// How deep a thread may be and still start sub-agents: 0 lets no thread delegate, 1 lets
    /// the owner's threads delegate but not their sub-agents; at most [`MAX_DEPTH`].
    #[serde(deserialize_with = "max_depth")]
    pub max_depth: u32,
    /// Sub-agents of one thread in a turn at once, those waiting for an agent included.
    #[serde(deserialize_with = "children_running")]
    pub children_running: usize,
    /// Sub-agents started by all threads together in the last 24 hours, archived ones
    /// included.
    #[serde(deserialize_with = "children_per_day")]
    pub children_per_day: usize,
    /// Sub-agents one thread keeps not archived: a guard against clutter only.
    #[serde(deserialize_with = "children_kept")]
    pub children_kept: usize,
    /// Turns of sub-agents that threads start in 24 hours, all threads together: each
    /// `threads_start`'s first turn and each `threads_send`.
    #[serde(deserialize_with = "child_turns_per_day")]
    pub child_turns_per_day: usize,
    /// How long one turn of a sub-agent, or a turn a sub-agent's result woke, may run once its
    /// agent has it; it is then stopped. At most [`MAX_TURN_TIMEOUT`].
    #[serde(deserialize_with = "child_turn_timeout")]
    pub child_turn_timeout: std::time::Duration,
    /// Turns a thread may be woken by its sub-agents' results in a row, without a message of
    /// the owner's in between; later results wait for the owner's next message.
    #[serde(deserialize_with = "wakes_without_owner")]
    pub wakes_without_owner: usize,
    /// Send a proposal review after more than this many tool calls, or after a delegated task.
    /// Zero disables both triggers.
    pub proposal_review_tool_calls: usize,
    /// The share of each subscription window (5 hours, weekly) kept for the owner: once a
    /// window's use reaches `100% - reserve`, sub-agents are neither started nor sent messages,
    /// and their results wait for the owner's next message. `"0%"` turns it off.
    pub reserve: Percent,
    pub team: fronde_protocol::team::TeamPolicy,
}

/// A percentage from `"0%"` to `"100%"`, written with its sign: `"30%"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent(pub u8);

impl std::fmt::Display for Percent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}%", self.0)
    }
}

impl<'de> Deserialize<'de> for Percent {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let expected = || {
            serde::de::Error::custom(
                "reserve: expected a percentage from \"0%\" to \"100%\", such as \"30%\"",
            )
        };
        let text = String::deserialize(d).map_err(|_| expected())?;
        let digits = text
            .strip_suffix('%')
            .map(str::trim_end)
            .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(expected)?;
        match digits.parse::<u8>() {
            Ok(value) if value <= 100 => Ok(Self(value)),
            _ => Err(expected()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SchedulesConfig {
    #[serde(deserialize_with = "schedule_wait_timeout")]
    pub wait_timeout: std::time::Duration,
}

impl Default for SchedulesConfig {
    fn default() -> Self {
        Self {
            wait_timeout: std::time::Duration::from_secs(24 * 60 * 60),
        }
    }
}

fn schedule_wait_timeout<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<std::time::Duration, D::Error> {
    let timeout = duration(d, "wait_timeout")?;
    chrono::TimeDelta::from_std(timeout).map_err(|_| {
        serde::de::Error::custom("wait_timeout is too long; give a duration such as 24h")
    })?;
    Ok(timeout)
}

/// The longest `[threads] child_turn_timeout` allowed.
pub const MAX_TURN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The greatest count a `[threads]` limit takes.
pub const MAX_COUNT: i64 = 1_000;

/// The deepest `[threads] max_depth` allowed.
pub const MAX_DEPTH: u32 = 3;

impl Default for ThreadsConfig {
    fn default() -> Self {
        Self {
            max_running: 3,
            idle_stop: std::time::Duration::from_secs(10 * 60),
            max_depth: 1,
            children_running: 3,
            children_per_day: 30,
            children_kept: 200,
            child_turns_per_day: 100,
            child_turn_timeout: std::time::Duration::from_secs(30 * 60),
            wakes_without_owner: 10,
            proposal_review_tool_calls: 8,
            reserve: Percent(30),
            team: Default::default(),
        }
    }
}

fn max_running<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "max_running", "a number of agents")
}

fn children_running<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "children_running", "a number of sub-agents")
}

fn children_per_day<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "children_per_day", "a number of sub-agents")
}

fn children_kept<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "children_kept", "a number of sub-agents")
}

fn child_turns_per_day<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "child_turns_per_day", "a number of turns")
}

fn wakes_without_owner<'de, D: serde::Deserializer<'de>>(d: D) -> Result<usize, D::Error> {
    count(d, "wakes_without_owner", "a number of turns")
}

/// A whole number from 1 to [`MAX_COUNT`], for the key `key`.
fn count<'de, D: serde::Deserializer<'de>>(d: D, key: &str, what: &str) -> Result<usize, D::Error> {
    let expected = format!("{key}: expected {what} from 1 to {MAX_COUNT}");
    match RawLimit::deserialize(d)? {
        RawLimit::Integer(count) if (1..=MAX_COUNT).contains(&count) => {
            usize::try_from(count).map_err(|_| serde::de::Error::custom(expected))
        }
        _ => Err(serde::de::Error::custom(expected)),
    }
}

fn max_depth<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let expected = format!("max_depth: expected a depth from 0 to {MAX_DEPTH}");
    match RawLimit::deserialize(d)? {
        RawLimit::Integer(depth) if (0..=i64::from(MAX_DEPTH)).contains(&depth) => {
            u32::try_from(depth).map_err(|_| serde::de::Error::custom(expected))
        }
        _ => Err(serde::de::Error::custom(expected)),
    }
}

fn idle_stop<'de, D: serde::Deserializer<'de>>(d: D) -> Result<std::time::Duration, D::Error> {
    duration(d, "idle_stop")
}

fn child_turn_timeout<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<std::time::Duration, D::Error> {
    let timeout = duration(d, "child_turn_timeout")?;
    if timeout > MAX_TURN_TIMEOUT {
        return Err(serde::de::Error::custom(format!(
            "child_turn_timeout: at most {}, not {}",
            duration_text(MAX_TURN_TIMEOUT),
            duration_text(timeout)
        )));
    }
    Ok(timeout)
}

/// A duration as humans write it: `"10m"`, `"1h 30m"`, `"90s"`; above zero.
fn duration<'de, D: serde::Deserializer<'de>>(
    d: D,
    key: &str,
) -> Result<std::time::Duration, D::Error> {
    let expected = "expected a duration above zero such as \"10m\", \"1h\" or \"90s\"";
    let text = String::deserialize(d)
        .map_err(|_| serde::de::Error::custom(format!("{key}: {expected}")))?;
    let parsed = text
        .parse::<jiff::SignedDuration>()
        .ok()
        .filter(|duration| duration.is_positive())
        .and_then(|duration| std::time::Duration::try_from(duration).ok());
    match parsed {
        Some(duration) => Ok(duration),
        None => Err(serde::de::Error::custom(format!(
            "{key}: {expected}, not {text:?}"
        ))),
    }
}

/// A duration as `[threads] idle_stop` writes it: `10m`, `1h 30m`.
pub fn duration_text(duration: std::time::Duration) -> String {
    match jiff::SignedDuration::try_from(duration) {
        Ok(duration) => format!("{duration:#}"),
        Err(_) => format!("{duration:?}"),
    }
}

/// A limit as TOML writes it: a number, or a string (a size, or `"none"`).
#[derive(Deserialize)]
#[serde(untagged)]
enum RawLimit {
    Integer(i64),
    Float(f64),
    Text(String),
}

fn memory_limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    size_limit(d, "memory")
}

fn total_memory_limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    size_limit(d, "total_memory")
}

fn size_limit<'de, D: serde::Deserializer<'de>>(d: D, key: &str) -> Result<Option<u64>, D::Error> {
    let expected = format!("{key}: expected a size such as \"2G\" or \"512M\", or \"none\"");
    match RawLimit::deserialize(d)? {
        RawLimit::Text(text) if text == "none" => Ok(None),
        RawLimit::Text(text) => parse_size(&text)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom(format!("{expected}, not {text:?}"))),
        RawLimit::Integer(bytes) if bytes > 0 => Ok(Some(bytes.unsigned_abs())),
        _ => Err(serde::de::Error::custom(expected)),
    }
}

/// A size in bytes, as systemd writes it: a number with an optional `K`, `M`, `G` or `T`
/// (powers of 1024); `None` unless it is above zero.
pub fn parse_size(text: &str) -> Option<u64> {
    let text = text.trim();
    let (number, unit) = match text.char_indices().last()? {
        (at, c) if c.is_ascii_alphabetic() => (&text[..at], c.to_ascii_uppercase()),
        _ => (text, 'B'),
    };
    let shift = match unit {
        'B' => 0,
        'K' => 10,
        'M' => 20,
        'G' => 30,
        'T' => 40,
        _ => return None,
    };
    if number.is_empty() || !number.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let bytes = number.parse::<f64>().ok()? * 2f64.powi(shift);
    // Below 2^64, so the cast is exact enough and never saturates.
    (1.0..1.8e19).contains(&bytes).then_some(bytes as u64)
}

fn cpus_limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let expected = "cpus: expected a number of CPUs above 0, such as 2 or 0.5, or \"none\"";
    let cpus = match RawLimit::deserialize(d)? {
        RawLimit::Text(text) if text == "none" => return Ok(None),
        RawLimit::Integer(cpus) => cpus as f64,
        RawLimit::Float(cpus) => cpus,
        RawLimit::Text(_) => return Err(serde::de::Error::custom(expected)),
    };
    // systemd counts in percent: at least 1 % of one CPU.
    if (0.01..=100_000.0).contains(&cpus) {
        Ok(Some(cpus))
    } else {
        Err(serde::de::Error::custom(expected))
    }
}

fn tasks_limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let expected = "tasks: expected a number of processes and threads above 0, or \"none\"";
    match RawLimit::deserialize(d)? {
        RawLimit::Text(text) if text == "none" => Ok(None),
        RawLimit::Integer(tasks) if tasks > 0 => Ok(Some(tasks.unsigned_abs())),
        _ => Err(serde::de::Error::custom(expected)),
    }
}

/// The origin a stored `[agent] oauth_token` is stored for: Claude's API, which it opens.
pub const CLAUDE_ORIGIN: &str = "https://api.anthropic.com";

/// The providers a thread may run on. `[agent]` holds their shared settings and Claude's command.
pub const PROVIDERS: [&str; 4] = ["claude", "codex", "agy", opencode::PROVIDER];

/// Checks that a thread may run on `provider`: one of [`PROVIDERS`].
pub fn check_provider(provider: &str) -> anyhow::Result<()> {
    if PROVIDERS.contains(&provider) {
        return Ok(());
    }
    bail!("unknown provider {provider:?}; use claude, codex, agy or opencode");
}

/// Whether work can start on `provider` without an owner message.
/// `fronde_agent::provider::Provider::background_turns` says the same, which a test of the server
/// pins.
pub fn runs_background_turns(provider: &str) -> bool {
    provider != "agy"
}

/// The provider whose accounts sign in by device code.
pub const CODEX: &str = "codex";

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            command: vec!["claude-agent-acp".to_string()],
            env: BTreeMap::new(),
            sandbox: true,
            read: Vec::new(),
            oauth_token: None,
            limits: AgentLimits::default(),
        }
    }
}

/// Variables `[agent] env` may not set: Fronde sets the agent's home and temporary directory,
/// and the others point at the owner's session, its buses and the service's credentials, or at
/// a Claude directory, which would hold one sign-in for every thread.
fn reserved_agent_variable(name: &str) -> bool {
    matches!(
        name,
        "HOME" | "TMPDIR" | "CREDENTIALS_DIRECTORY" | "CLAUDE_CONFIG_DIR"
    ) || name.starts_with("XDG_")
        || name.starts_with("DBUS_")
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    pub token: Secret,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataConfig {
    /// Where Fronde keeps its files. Left out, [`default_data_dir`]; `load` fills it in.
    #[serde(default)]
    pub dir: PathBuf,
    pub timezone: chrono_tz::Tz,
    #[serde(default = "default_user")]
    pub user: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MemoryConfig {
    pub memory_limit: usize,
    pub user_limit: usize,
    pub git: bool,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            memory_limit: 4000,
            user_limit: 2000,
            git: true,
        }
    }
}

/// One `[[sources]]` entry.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SourceConfig {
    /// An upstream MCP server, whose tools become `{name}_{tool}`.
    Mcp(UpstreamConfig),
    /// A tool component (`.wasm`), run in the sandbox with what this entry grants it.
    Component(ComponentConfig),
}

impl SourceConfig {
    pub fn name(&self) -> &str {
        match self {
            Self::Mcp(m) => &m.name,
            Self::Component(c) => &c.name,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpstreamConfig {
    pub name: String,
    pub url: Option<Url>,
    /// Allow the URL's origin to resolve to addresses on the host or its local networks.
    #[serde(default)]
    pub local: bool,
    pub command: Option<Vec<String>>,
    /// Opt in to Linux confinement for this command.
    #[serde(default)]
    pub sandbox: bool,
    pub token: Option<Secret>,
    /// Variables given to a command, resolved for each start.
    #[serde(default)]
    pub env: BTreeMap<String, Secret>,
    /// TCP destination ports for a command. An empty list denies all TCP connections.
    pub connect_ports: Option<Vec<u16>>,
}

impl UpstreamConfig {
    /// Whether this source needs the store when it starts.
    pub fn uses_stored_secrets(&self) -> bool {
        self.token
            .iter()
            .chain(self.env.values())
            .any(|secret| matches!(secret, Secret::Stored { .. }))
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentConfig {
    pub name: String,
    /// The component's `.wasm` file.
    pub path: PathBuf,
    /// Its manifest; by default the `.toml` file beside `path` with the same name.
    pub manifest: Option<PathBuf>,
    /// SHA-256 of the `.wasm` file, as `fronde check` prints it: approves this build.
    pub sha256: Option<String>,
    /// SHA-256 of the manifest: approves what the component asks for.
    pub manifest_sha256: Option<String>,
    /// Origins the component may reach, each one its manifest asks for.
    #[serde(default)]
    pub allow: Vec<Allow>,
    /// What the component reads through `settings.get`, checked against its manifest; never
    /// secrets.
    #[serde(default)]
    pub settings: BTreeMap<String, String>,
    /// Secrets the host adds to requests for an allowed origin.
    #[serde(default)]
    pub credentials: Vec<CredentialConfig>,
}

impl ComponentConfig {
    /// The manifest's path: `manifest`, or `path` with a `.toml` extension.
    pub fn manifest_path(&self) -> PathBuf {
        self.manifest
            .clone()
            .unwrap_or_else(|| self.path.with_extension("toml"))
    }
}

/// An origin a component may reach: `"https://cloud.example"`, or
/// `{ origin = "http://192.168.1.10:5232", local = true }` for a server on the host or its
/// network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allow {
    pub origin: Origin,
    /// Whether it may resolve to a local address (loopback, private, link-local).
    pub local: bool,
}

impl<'de> Deserialize<'de> for Allow {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{self, MapAccess, Visitor, value::MapAccessDeserializer};

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Table {
            origin: Origin,
            #[serde(default)]
            local: bool,
        }

        struct AllowVisitor;

        impl<'de> Visitor<'de> for AllowVisitor {
            type Value = Allow;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str(
                    "an origin such as \"https://cloud.example\", or { origin = \"…\", local = true }",
                )
            }

            fn visit_str<E: de::Error>(self, s: &str) -> Result<Allow, E> {
                Ok(Allow {
                    origin: Origin::parse(s).map_err(E::custom)?,
                    local: false,
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Allow, A::Error> {
                let t = Table::deserialize(MapAccessDeserializer::new(map))?;
                Ok(Allow {
                    origin: t.origin,
                    local: t.local,
                })
            }
        }

        d.deserialize_any(AllowVisitor)
    }
}

/// A secret the host sends to one origin: exactly one of `basic` or `bearer`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialConfig {
    pub origin: Origin,
    pub basic: Option<BasicCredential>,
    pub bearer: Option<Secret>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BasicCredential {
    pub username: String,
    pub password: Secret,
}

/// A secret is never written in the TOML: it points to a file, an environment variable, or, in a
/// component's credentials, a URL upstream server's token and an account's `oauth_token` only, a
/// secret stored encrypted in `fronde.db`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Secret {
    File {
        file: PathBuf,
    },
    Env {
        env: String,
    },
    /// The secret `fronde secret set` stored under this name. Only what names it opens it, for
    /// its origin (the preparation of a component, the start of an upstream server, the
    /// agent's start), so [`Secret::resolve`] refuses it.
    Stored {
        stored: String,
    },
}

/// Per-user data directory used when `[data] dir` is not set: `$XDG_DATA_HOME/fronde`, else
/// `~/.local/share/fronde` on Linux and other Unixes, the platform's equivalent on macOS and
/// Windows.
pub fn default_data_dir() -> Option<PathBuf> {
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        xdg_data_dir(
            std::env::var_os("XDG_DATA_HOME").map(PathBuf::from),
            etcetera::home_dir().ok(),
        )
    }
    #[cfg(any(target_os = "macos", windows))]
    {
        use etcetera::BaseStrategy as _;
        let dir = etcetera::base_strategy::choose_native_strategy()
            .ok()
            .filter(|d| d.home_dir().is_absolute())?
            .data_dir()
            .join("fronde");
        // Same layout as before the switch from `directories`: %APPDATA%\fronde\data on Windows.
        #[cfg(windows)]
        let dir = dir.join("data");
        Some(dir)
    }
}

/// The XDG rule: an absolute `XDG_DATA_HOME` wins, then `HOME/.local/share` (an absolute home only).
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
pub fn xdg_data_dir(xdg_data_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let base = match xdg_data_home {
        Some(p) if p.is_absolute() => p,
        _ => home.filter(|h| h.is_absolute())?.join(".local/share"),
    };
    Some(base.join("fronde"))
}

impl Secret {
    /// Make a relative secret file path relative to `base`, the config file's directory, so it
    /// does not depend on the directory Fronde was started from.
    fn anchor(&mut self, base: &Path) {
        if let Secret::File { file } = self
            && file.is_relative()
        {
            *file = base.join(&*file);
        }
    }

    /// Refuse a stored secret where only a file or an environment variable may be, saying so
    /// for `place`.
    fn not_stored(&self, place: &str) -> anyhow::Result<()> {
        if let Secret::Stored { stored } = self {
            bail!(
                "{place} = {{ stored = {stored:?} }}: a stored secret can only be a component's \
                 credential, in [[sources.credentials]]; use {{ file = \"…\" }} or \
                 {{ env = \"…\" }} here"
            );
        }
        Ok(())
    }

    /// The value of a file or environment secret. A stored secret is refused: only the
    /// preparation of the component whose credential names it opens it.
    pub fn resolve(&self) -> anyhow::Result<SecretString> {
        match self {
            Secret::Stored { stored } => bail!(
                "the stored secret {stored} is opened only when the component whose credential \
                 names it is prepared"
            ),
            Secret::File { file } => {
                crate::private::check_secret_file(file)?;
                let mut s = std::fs::read_to_string(file)
                    .with_context(|| format!("cannot read secret file {}", file.display()))?;
                let trimmed = s.trim_end_matches(['\n', '\r']).to_owned();
                s.zeroize();
                Ok(SecretString::from(trimmed))
            }
            Secret::Env { env } => {
                // `std::env::var` would fail with `NotUnicode`, which prints the value.
                let Some(value) = std::env::var_os(env) else {
                    bail!(
                        "environment variable {env} is not set; set it or use {{ file = \"…\" }}"
                    );
                };
                // The value is left out of the message: it stays in the environment anyway.
                let value = value.into_string().map_err(|_| {
                    anyhow::anyhow!(
                        "environment variable {env} must be valid UTF-8; fix its value or use \
                         {{ file = \"…\" }}"
                    )
                })?;
                Ok(SecretString::from(value))
            }
        }
    }
}

fn default_listen() -> SocketAddr {
    "127.0.0.1:8484".parse().expect("valid default address")
}

fn default_user() -> String {
    "me".to_string()
}

/// Prefixes of the hub's own tools (`search_tools`, `use_tool`, `accounts_*`, `memory_*`,
/// `code_run_python`, `user_*`, `threads_*`, `integrations_*`, `services_*`, `skill_*`,
/// `schedules_*`, `routine_*`, `browser_*`) and of its source name. Components cannot use these prefixes.
pub const RESERVED_TOOL_PREFIXES: [&str; 14] = [
    "accounts_",
    "browser_",
    "code_",
    "hub_",
    "integrations_",
    "memory_",
    "routine_",
    "schedules_",
    "search_",
    "services_",
    "skill_",
    "threads_",
    "use_",
    "user_",
];

/// True for names usable as tool prefixes: `^[a-z][a-z0-9_]{0,63}$`.
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z'))
        && name.len() <= 64
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
}

pub fn load(path: &Path) -> anyhow::Result<Config> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read config {}", path.display()))?;
    // Relative paths in the file are read from its directory, made absolute so that every path
    // derived from them (agent cwd, memory, database) is absolute too.
    let abs = std::path::absolute(path)
        .with_context(|| format!("cannot resolve config path {}", path.display()))?;
    let base: PathBuf = abs
        .parent()
        .unwrap_or(Path::new("/"))
        .components()
        .collect();
    let mut config = parse(&text, &base, &path.display().to_string())?;
    config.path = Some(base.join(abs.file_name().unwrap_or_default()));
    Ok(config)
}

/// The configuration `text` holds, for a file in the directory `base` (absolute), with every
/// check [`load`] makes: what Fronde would start with if the file held `text`. Its `path` is
/// unset.
pub fn load_str(text: &str, base: &Path) -> anyhow::Result<Config> {
    parse(text, base, "")
}

/// [`load_str`], its errors naming the file `name` when there is one.
fn parse(text: &str, base: &Path, name: &str) -> anyhow::Result<Config> {
    let invalid = || {
        if name.is_empty() {
            "invalid config".to_owned()
        } else {
            format!("invalid config {name}")
        }
    };
    replaced_sections(text).with_context(invalid)?;
    let mut config: Config = toml::from_str(text).with_context(invalid)?;
    if config.data.dir.as_os_str().is_empty() {
        config.data.dir = default_data_dir().context(
            "cannot work out the default data directory (no home directory); set [data] dir",
        )?;
    }
    if config.data.dir.is_relative() {
        config.data.dir = base.join(&config.data.dir).components().collect();
    }
    config.server.token.anchor(base);
    config.server.token.not_stored("server.token")?;
    if let Some(password) = config.web.as_mut().and_then(|web| web.password.as_mut()) {
        password.anchor(base);
        password.not_stored("web.password")?;
    }
    if let Some(package) = &mut config.browser.firefox_package {
        *package = base.join(&*package);
    }
    config.check_web()?;
    check_team(&config.threads.team)?;
    for source in &mut config.sources {
        match source {
            SourceConfig::Mcp(m) => {
                for (variable, secret) in &mut m.env {
                    secret.anchor(base);
                    if let Secret::Stored { stored } = secret {
                        fronde_db::secrets::check_name(stored)
                            .with_context(|| format!("source {:?}: env.{variable}", m.name))?;
                    }
                }
                if let Some(t) = &mut m.token {
                    t.anchor(base);
                    if let Secret::Stored { stored } = t {
                        let name = &m.name;
                        fronde_db::secrets::check_name(stored)
                            .with_context(|| format!("source {name:?}: token"))?;
                    }
                }
            }
            SourceConfig::Component(c) => {
                c.path = base.join(&c.path);
                if let Some(m) = &mut c.manifest {
                    *m = base.join(&*m);
                }
                for credential in &mut c.credentials {
                    if let Some(b) = &mut credential.basic {
                        b.password.anchor(base);
                    }
                    if let Some(t) = &mut credential.bearer {
                        t.anchor(base);
                    }
                }
            }
        }
    }
    config.secrets.master_key_file = Some(match &config.secrets.master_key {
        None => base.join(fronde_db::master_key::FILE_NAME),
        Some(Secret::File { file }) => base.join(file).components().collect(),
        Some(_) => bail!(
            "[secrets] master_key must be {{ file = \"…\" }}: the master key never comes from \
             the environment, which the processes Fronde starts may inherit, nor from the store it \
             opens"
        ),
    });
    // Set by systemd, for this process only, when the unit loads credentials.
    config.secrets.credentials_dir = std::env::var_os("CREDENTIALS_DIRECTORY")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from);
    if let Some(python) = &mut config.python {
        python.dir = base.join(&python.dir).components().collect();
        if config.sources.iter().any(|s| s.name() == PYTHON_SOURCE) {
            bail!(
                "source name \"{PYTHON_SOURCE}\" is taken by [python]'s code_run_python; pick another name"
            );
        }
    }
    check_sources(&config.sources)?;
    for name in config.agent.env.keys() {
        #[cfg(windows)]
        if name.eq_ignore_ascii_case("USERPROFILE") {
            bail!("remove {name} from [agent] env. Fronde sets USERPROFILE to the thread's home");
        }
        if reserved_agent_variable(name) {
            bail!(
                "[agent] env: {name} cannot be set here: Fronde gives the agent its own HOME and \
                 TMPDIR in the data directory, with its own Claude directory, and never passes \
                 XDG_*, DBUS_*, CREDENTIALS_DIRECTORY or CLAUDE_CONFIG_DIR, which point at your \
                 session or one sign-in for every thread; remove it"
            );
        }
        if let Some(provider) = signs_in(name) {
            bail!(
                "[agent] env sets {name}, which decides how {provider}'s agent signs in: Fronde \
                 gives each agent its own account's token and nothing else; name the token in \
                 [accounts.<name>] oauth_token (or the legacy [agent] oauth_token), never in \
                 fronde.toml, and remove {name} from env"
            );
        }
    }
    for dir in &mut config.agent.read {
        *dir = base.join(&*dir).components().collect();
    }
    if let Some(token) = &mut config.agent.oauth_token {
        token.anchor(base);
        if let Secret::Stored { stored } = token {
            fronde_db::secrets::check_name(stored).context("[agent] oauth_token")?;
        }
    }
    for account in config.accounts.values_mut() {
        for token in account
            .oauth_token
            .iter_mut()
            .chain(account.api_keys.values_mut())
        {
            token.anchor(base);
        }
    }
    check_links(&mut config, base)?;
    check_shared_secrets(&config)?;
    check_accounts(&config)?;
    if !config.agent.sandbox {
        let mut accounts = config.accounts.keys();
        if let (Some(one), Some(other)) = (accounts.next(), accounts.next()) {
            bail!(
                "[agent] sandbox = false with [accounts.{one}] and [accounts.{other}]: an \
                 unconfined agent signed in with one could read the other's token; keep the \
                 sandbox on, or remove the line"
            );
        }
    }
    // Read once, here: `Config::accounts` stays pure, and `serve` and `check` refuse what
    // `check_inherited` finds. Only Claude's: an account may name one as its token. Codex's are
    // never used, and every agent's environment drops them.
    config.inherited = sign_in_vars(LEGACY_PROVIDER)
        .iter()
        .filter(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
        .map(|name| (*name).to_owned())
        .collect();
    Ok(config)
}

/// Where a secret is read from, as two references are compared: the same stored name, the same
/// variable, or the same file, however its path is written (`..`, a link: the file it leads to,
/// by device and inode).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum SecretPlace {
    Stored(String),
    Env(String),
    #[cfg(unix)]
    Inode(u64, u64),
    Path(PathBuf),
}

impl SecretPlace {
    fn of(secret: &Secret) -> Self {
        match secret {
            Secret::Stored { stored } => Self::Stored(stored.clone()),
            Secret::Env { env } => Self::of_env(env),
            Secret::File { file } => Self::of_file(file),
        }
    }

    fn of_env(name: &str) -> Self {
        #[cfg(windows)]
        return Self::Env(name.to_uppercase());
        #[cfg(not(windows))]
        Self::Env(name.to_owned())
    }

    fn of_file(file: &Path) -> Self {
        #[cfg(unix)]
        if let Ok(metadata) = std::fs::metadata(file) {
            use std::os::unix::fs::MetadataExt;
            return Self::Inode(metadata.dev(), metadata.ino());
        }
        match std::fs::canonicalize(file) {
            Ok(file) => Self::Path(file),
            Err(_) => Self::Path(lexical(file)),
        }
    }
}

/// `path` with `.` and `..` resolved by name only, for a file that does not exist yet.
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// What a secret reference reads from, for a message: never a value.
fn secret_place(secret: &Secret) -> String {
    match secret {
        Secret::Stored { stored } => format!("the stored secret {stored}"),
        Secret::Env { env } => format!("the environment variable {env}"),
        Secret::File { file } => format!("the file {}", file.display()),
    }
}

/// Refuses a secret of Fronde's own (`server.token`, `web.password`, an account's token, the
/// master key) that a source reads too: the same stored name, variable or file would give the
/// source Fronde's credential. Two sources may share one; `[agent] env` never sets the variable
/// of Fronde's own secret.
fn check_shared_secrets(config: &Config) -> anyhow::Result<()> {
    // (key naming it, the secret, whether it is Fronde's own)
    let mut named: Vec<(String, Secret, bool)> =
        vec![("server.token".to_owned(), config.server.token.clone(), true)];
    if let Some(password) = config.web.as_ref().and_then(|web| web.password.as_ref()) {
        named.push(("web.password".to_owned(), password.clone(), true));
    }
    if let Some(token) = &config.agent.oauth_token {
        named.push(("[agent] oauth_token".to_owned(), token.clone(), true));
    }
    for link in config.links() {
        if !matches!(link.token, Secret::Stored { .. }) {
            let key = if link.central_table {
                "[central] token".to_owned()
            } else {
                format!("[links.{}] token", link.name)
            };
            named.push((key, link.token, true));
        }
    }
    for (name, account) in &config.accounts {
        if let Some(token) = &account.oauth_token {
            named.push((
                format!("[accounts.{name}] oauth_token"),
                token.clone(),
                true,
            ));
        }
        for (id, key) in &account.api_keys {
            named.push((
                format!("[accounts.{name}] api_keys.{id}"),
                key.clone(),
                true,
            ));
        }
    }
    if let Some(file) = &config.secrets.master_key_file {
        named.push((
            "[secrets] master_key".to_owned(),
            Secret::File { file: file.clone() },
            true,
        ));
    }
    for source in &config.sources {
        let name = source.name();
        match source {
            SourceConfig::Mcp(m) => {
                if let Some(token) = &m.token {
                    named.push((format!("source {name:?}: token"), token.clone(), false));
                }
                for (variable, secret) in &m.env {
                    named.push((
                        format!("source {name:?}: env.{variable}"),
                        secret.clone(),
                        false,
                    ));
                }
            }
            SourceConfig::Component(c) => {
                for credential in &c.credentials {
                    let secret = credential.basic.as_ref().map(|b| &b.password);
                    if let Some(secret) = secret.or(credential.bearer.as_ref()) {
                        named.push((
                            format!("source {name:?}: the credential for {}", credential.origin),
                            secret.clone(),
                            false,
                        ));
                    }
                }
            }
        }
    }
    let (own, sources): (Vec<_>, Vec<_>) = named.iter().partition(|(_, _, own)| *own);
    let own: BTreeMap<SecretPlace, (&str, &Secret)> = own
        .into_iter()
        .map(|(key, secret, _)| (SecretPlace::of(secret), (key.as_str(), secret)))
        .collect();
    for (key, secret, _) in sources {
        if let Some((other, first)) = own.get(&SecretPlace::of(secret)) {
            bail!(
                "{other} and {key} both read their secret from {}: the source would get \
                 Fronde's own credential; give the source a secret of its own",
                secret_place(first)
            );
        }
    }
    for name in config.agent.env.keys() {
        if let Some((key, _)) = own.get(&SecretPlace::of_env(name)) {
            bail!(
                "[agent] env sets {name}, the variable {key} is read from: the agent would get a \
                 value under a secret's name; remove {name} from env"
            );
        }
    }
    Ok(())
}

/// The rules of `[central]` and `[links]`, and their token paths made absolute.
fn check_links(config: &mut Config, base: &Path) -> anyhow::Result<()> {
    if config.central.is_some() && config.links.contains_key(CENTRAL_LINK) {
        bail!(
            "[central] and [links.{CENTRAL_LINK}] name the same link: remove [central], which \
             [links.{CENTRAL_LINK}] replaces"
        );
    }
    if let Some(central) = &mut config.central {
        route_origin(central.url.as_str()).context("[central] url")?;
        central.token.anchor(base);
        if let Secret::Stored { stored } = &central.token {
            fronde_db::secrets::check_name(stored).context("[central] token")?;
        }
    }
    for (name, link) in &mut config.links {
        fronde_db::secrets::check_name(name).with_context(|| format!("[links.{name}]"))?;
        if link.routes.is_empty() {
            bail!("[links.{name}] routes: give at least one address");
        }
        let mut origins = Vec::new();
        for route in &link.routes {
            let origin =
                route_origin(route.as_str()).with_context(|| format!("[links.{name}] routes"))?;
            if origins.contains(&origin) {
                bail!("[links.{name}] routes: {origin} is listed twice");
            }
            origins.push(origin);
        }
        link.token.anchor(base);
        if let Secret::Stored { stored } = &link.token {
            fronde_db::secrets::check_name(stored)
                .with_context(|| format!("[links.{name}] token"))?;
        }
    }
    if config.web.is_none() && !config.links().is_empty() {
        bail!("a link needs [web]: the target shows this node's chat");
    }
    Ok(())
}

fn check_team(team: &fronde_protocol::team::TeamPolicy) -> anyhow::Result<()> {
    for (name, ladder) in [
        ("lookup", &team.lookup),
        ("mechanical", &team.mechanical),
        ("implement", &team.implement),
        ("hard", &team.hard),
        ("review", &team.review),
    ] {
        for choice in ladder.iter().flatten() {
            if choice.provider == "agy" {
                bail!(
                    "[threads.team] {name}: agy runs only on turns the owner starts, never on a \
                     delegated task; set provider to claude, codex or opencode"
                );
            }
            if !PROVIDERS.contains(&choice.provider.as_str()) {
                bail!(
                    "[threads.team] {name}: unknown provider {:?}; set provider to claude, codex or \
                     opencode",
                    choice.provider
                );
            }
            if choice.model.trim().is_empty() {
                bail!("[threads.team] {name}: empty model; set model to a model identifier");
            }
        }
    }
    Ok(())
}

/// The rules of `[accounts]`, each refusal naming its key. Their tokens are anchored, and checked
/// against every other secret by [`check_shared_secrets`], before.
fn check_accounts(config: &Config) -> anyhow::Result<()> {
    if config.accounts.is_empty() {
        return Ok(());
    }
    if config.agent.oauth_token.is_some() {
        bail!(
            "[agent] oauth_token and [accounts] are both set: move the token to the oauth_token \
             of an account, [accounts.<name>] oauth_token, and remove it from [agent]"
        );
    }
    for (name, account) in &config.accounts {
        if !is_valid_name(name) {
            bail!("[accounts.{name:?}]: an account's name must match ^[a-z][a-z0-9_]{{0,63}}$");
        }
        check_provider(&account.provider)
            .with_context(|| format!("[accounts.{name}] provider = {:?}", account.provider))?;
        if account.provider != opencode::PROVIDER
            && (!account.api_keys.is_empty()
                || !account.sign_in.is_empty()
                || account.model.is_some())
        {
            bail!(
                "[accounts.{name}]: api_keys, sign_in and model are for opencode accounts only; \
                 remove them"
            );
        }
        if account.provider == opencode::PROVIDER {
            check_opencode_account(name, account)?;
            continue;
        }
        if account.provider != LEGACY_PROVIDER {
            if account.oauth_token.is_some() {
                bail!(
                    "[accounts.{name}] takes no oauth_token for {}: remove the line, then run \
                     `fronde account login {name}` or send a message in a thread on it",
                    account.provider
                );
            }
            continue;
        }
        let Some(token) = &account.oauth_token else {
            bail!(
                "[accounts.{name}] has no oauth_token: set oauth_token = {{ stored = \"…\" }}, \
                 {{ file = \"…\" }} or {{ env = \"…\" }}, the token `claude setup-token` prints"
            );
        };
        if let Secret::Stored { stored } = token {
            fronde_db::secrets::check_name(stored)
                .with_context(|| format!("[accounts.{name}] oauth_token"))?;
        }
    }
    check_defaults(config)
}

/// An OpenCode account's model providers: each connected one way, and no Claude subscription.
fn check_opencode_account(name: &str, account: &AccountConfig) -> anyhow::Result<()> {
    if account.oauth_token.is_some() {
        bail!(
            "[accounts.{name}] takes no oauth_token for opencode: a Claude subscription goes \
             through a claude account; for an API key, set api_keys.<model provider>"
        );
    }
    for (id, key) in &account.api_keys {
        if !opencode::is_model_provider(id) {
            bail!(
                "[accounts.{name}] api_keys.{id:?}: use the model provider's id as OpenCode lists \
                 it, such as openrouter"
            );
        }
        if let Secret::Stored { stored } = key {
            fronde_db::secrets::check_name(stored)
                .with_context(|| format!("[accounts.{name}] api_keys.{id}"))?;
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for id in &account.sign_in {
        if opencode::sign_in(id).is_none() {
            let offered: Vec<&str> = opencode::SIGN_INS.iter().map(|method| method.id).collect();
            bail!(
                "[accounts.{name}] sign_in {id:?}: Fronde offers {}; connect another model \
                 provider with api_keys.{id}. A Claude subscription goes through a claude account",
                offered.join(", ")
            );
        }
        if !seen.insert(id) {
            bail!("[accounts.{name}] sign_in lists {id} twice");
        }
        if account.api_keys.contains_key(id) {
            bail!("[accounts.{name}] connects {id} twice: keep either sign_in or api_keys.{id}");
        }
    }
    if let Some(model) = &account.model {
        let Some(id) = opencode::model_provider(model) else {
            bail!(
                "[accounts.{name}] model = {model:?}: write it as OpenCode names it, \
                 provider/model, such as openrouter/anthropic/claude-sonnet-4.5"
            );
        };
        if !account.api_keys.contains_key(id) && !account.sign_in.iter().any(|known| known == id) {
            bail!(
                "[accounts.{name}] model = {model:?} is on {id}, which the account does not \
                 connect: add {id} to api_keys or sign_in, or name a model of a connected one"
            );
        }
    }
    Ok(())
}

/// A provider with several accounts has exactly one default: Fronde never picks which
/// subscription pays.
fn check_defaults(config: &Config) -> anyhow::Result<()> {
    let providers: std::collections::BTreeSet<&str> = config
        .accounts
        .values()
        .map(|account| account.provider.as_str())
        .collect();
    for provider in providers {
        let accounts: Vec<(&str, bool)> = config
            .accounts
            .iter()
            .filter(|(_, account)| account.provider == provider)
            .map(|(name, account)| (name.as_str(), account.default))
            .collect();
        let defaults: Vec<&str> = accounts
            .iter()
            .filter(|(_, default)| *default)
            .map(|(name, _)| *name)
            .collect();
        if let [first, second, ..] = defaults[..] {
            bail!(
                "[accounts.{first}] and [accounts.{second}] are both default = true on \
                 {provider}: a provider has one default account; remove the key from one"
            );
        }
        if accounts.len() > 1 && defaults.is_empty() {
            let listed: Vec<String> = accounts
                .iter()
                .map(|(name, _)| format!("[accounts.{name}]"))
                .collect();
            bail!(
                "{} are on {provider} and none is the default: set default = true on one",
                listed.join(", ")
            );
        }
    }
    Ok(())
}

/// Give migration instructions for removed configuration keys.
fn replaced_sections(text: &str) -> anyhow::Result<()> {
    let Ok(table) = text.parse::<toml::Table>() else {
        return Ok(()); // the full parse reports it
    };
    if table
        .get("agent")
        .and_then(|agent| agent.get("builtin_tools"))
        .is_some()
    {
        bail!("delete [agent] builtin_tools: the shell and file tools are always on");
    }
    if let Some(old) = table.get("calendar") {
        bail!(
            "[calendar] is gone: the calendar is now a component. Replace the section with:\n\n\
             {}\n\
             The calendar shipped with this Fronde needs no hashes: `fronde check` says \
             \"approved: shipped with this build\". A calendar.wasm from elsewhere needs the \
             sha256 and manifest_sha256 that `fronde check` prints, added to the entry once you \
             have read its manifest. See the \"Configure the calendar\" guide.",
            calendar_source(old)
        );
    }
    if table.contains_key("users") {
        bail!(
            "[users] is gone: one Fronde serves one person. Remove the [users.<name>] sections \
             and set [web] password = {{ file = \"…\" }} or {{ env = \"…\" }}; [data] user \
             only names you"
        );
    }
    if let Some(toml::Value::Table(accounts)) = table.get("accounts") {
        for (name, account) in accounts {
            if let Some(key) = ["owner", "users", "default_for"]
                .into_iter()
                .find(|key| account.get(key).is_some())
            {
                bail!(
                    "[accounts.{name}] {key} is gone: accounts are not shared. Remove `owner`, \
                     `users` and `default_for`; mark one account of each provider `default = true`"
                );
            }
        }
    }
    if table.contains_key("mcp") {
        bail!(
            "[[mcp]] is gone: write each server as a [[sources]] entry with kind = \"mcp\" and \
             the same name, url or command, and token"
        );
    }
    Ok(())
}

/// The `[[sources]]` entry that replaces an old `[calendar]` section, with its values.
fn calendar_source(old: &toml::Value) -> String {
    let text = |key: &str, default: &str| {
        old.get(key)
            .and_then(toml::Value::as_str)
            .unwrap_or(default)
            .to_string()
    };
    let quoted = |s: &str| toml::Value::String(s.to_string()).to_string();
    let events = text(
        "events_url",
        "https://cloud.example/remote.php/dav/calendars/you/personal/",
    );
    let reminders = text(
        "reminders_url",
        "https://cloud.example/remote.php/dav/calendars/you/tasks/",
    );
    let username = text("username", "you");
    let password = old.get("password").map_or_else(
        || "{ env = \"FRONDE_CALDAV_PASSWORD\" }".to_string(),
        toml::Value::to_string,
    );
    let mut origins: Vec<Origin> = Vec::new();
    for url in [&events, &reminders] {
        if let Ok(url) = Url::parse(url)
            && let Ok(origin) = Origin::of_url(&url)
            && !origins.contains(&origin)
        {
            origins.push(origin);
        }
    }
    let allow: Vec<String> = origins
        .iter()
        .map(|o| match o.locality() {
            Locality::Public => quoted(&o.to_string()),
            Locality::Loopback | Locality::Local => {
                format!("{{ origin = {}, local = true }}", quoted(&o.to_string()))
            }
        })
        .collect();
    let mut entry = format!(
        "[[sources]]\n\
         kind = \"component\"\n\
         name = \"calendar\"\n\
         path = {}\n\
         # The origins of both URLs; a server on this machine or its network: {{ origin = \"…\", local = true }}\n\
         allow = [{}]\n\
         [sources.settings]\n\
         events_url = {}\n\
         reminders_url = {}\n",
        quoted(&shipped_calendar().map_or_else(
            || "/app/components/calendar.wasm".to_string(),
            |p| p.display().to_string()
        )),
        allow.join(", "),
        quoted(&events),
        quoted(&reminders),
    );
    for origin in &origins {
        if !origin.carries_credentials() {
            entry.push_str(
                "# Plain http: Fronde sends the password only over https or to this machine (in \
                 Docker, the container). Serve CalDAV over https.\n",
            );
        }
        entry.push_str(&format!(
            "[[sources.credentials]]\n\
             origin = {}\n\
             basic = {{ username = {}, password = {password} }}\n",
            quoted(&origin.to_string()),
            quoted(&username),
        ));
    }
    entry
}

/// The directory [`shipped_component`] looks in first, when a program set one.
static SHIPPED_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

/// Says where the shipped components are, for a program that keeps them elsewhere than beside its
/// binary: the desktop application. The first call wins.
pub fn set_shipped_directory(directory: PathBuf) {
    let _ = SHIPPED_DIRECTORY.set(directory);
}

/// Where the shipped calendar component is: see [`shipped_component`].
pub fn shipped_calendar() -> Option<PathBuf> {
    shipped_component("calendar")
}

/// Where the component `name` shipped with this build is (`<name>.wasm`, its manifest beside
/// it): in the directory of [`set_shipped_directory`], beside the binary as in the image
/// (`/app/components`), or in `components/dist` of the checkout this binary was built from.
/// Canonical.
pub fn shipped_component(name: &str) -> Option<PathBuf> {
    if !is_valid_name(name) {
        return None;
    }
    let file = format!("{name}.wasm");
    let exe = std::env::current_exe().ok();
    let candidates = [
        SHIPPED_DIRECTORY.get().map(|d| d.join(&file)),
        exe.as_deref()
            .and_then(Path::parent)
            .map(|d| d.join("components").join(&file)),
        Some(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../components/dist")
                .join(&file),
        ),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|p| p.is_file())
        .and_then(|p| p.canonicalize().ok())
}

fn check_sources(sources: &[SourceConfig]) -> anyhow::Result<()> {
    let mut seen = std::collections::HashSet::new();
    for source in sources {
        let name = source.name();
        if matches!(name, "hub" | "browser") {
            bail!("source name {name:?} is reserved for the hub's own tools; pick another name");
        }
        // Whether [python] is on or not.
        if name == PYTHON_SOURCE {
            bail!(
                "source name \"{PYTHON_SOURCE}\" is reserved for [python]'s code_run_python; pick \
                 another name"
            );
        }
        // A server's form is headed with its name: never one that reads as Fronde's own.
        if matches!(name, "fronde" | "assistant") {
            bail!(
                "source name {name:?} is reserved: it would read as Fronde's own; pick another name"
            );
        }
        if !seen.insert(name) {
            bail!("source name {name:?} is used twice; names must be unique");
        }
        if !is_valid_name(name) {
            bail!("source name {name:?} must match ^[a-z][a-z0-9_]{{0,63}}$");
        }
        match source {
            SourceConfig::Mcp(m) => {
                let prefix = format!("{name}_");
                if let Some(reserved) = RESERVED_TOOL_PREFIXES
                    .iter()
                    .find(|r| prefix.starts_with(**r) || r.starts_with(&prefix))
                {
                    bail!(
                        "source name {name:?} is reserved for the hub's own tools ({reserved}…); pick another name"
                    );
                }
                if m.url.is_some() == m.command.is_some() {
                    bail!("source {name:?}: set exactly one of url or command");
                }
                if m.local && m.url.is_none() {
                    bail!("source {name:?}: local = true needs a url");
                }
                if m.url.is_some() && (!m.env.is_empty() || m.connect_ports.is_some() || m.sandbox)
                {
                    bail!("source {name:?}: env, connect_ports and sandbox need a command");
                }
                if m.command
                    .as_ref()
                    .is_some_and(|command| command.first().is_none_or(String::is_empty))
                {
                    bail!("source {name:?}: command must start with a program");
                }
                if m.command.is_some() && m.token.is_some() {
                    bail!("source {name:?}: token needs a url; use env to give a command a secret");
                }
                if m.command.is_some() && m.connect_ports.is_some() && !m.sandbox {
                    bail!("source {name:?}: connect_ports applies only with sandbox = true");
                }
                if m.connect_ports
                    .as_ref()
                    .is_some_and(|ports| ports.contains(&0))
                {
                    bail!("source {name:?}: connect_ports cannot include port 0");
                }
                for (variable, secret) in &m.env {
                    if variable.is_empty()
                        || variable.as_bytes()[0].is_ascii_digit()
                        || !variable
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                        || ["PATH", "TMPDIR"]
                            .iter()
                            .any(|reserved| variable.eq_ignore_ascii_case(reserved))
                    {
                        bail!(
                            "source {name:?}: env has an invalid or reserved variable name {variable:?}"
                        );
                    }
                    if names_account_token(variable).is_some()
                        || matches!(secret, Secret::Env { env } if names_account_token(env).is_some())
                    {
                        bail!(
                            "source {name:?}: env.{variable} names an agent's sign-in variable; give the server a secret of its own"
                        );
                    }
                }
                // An account's token goes to its agents only: never to a server, as its token
                // or in its command's environment.
                if let Some(Secret::Env { env }) = &m.token
                    && let Some(provider) = names_account_token(env)
                {
                    bail!(
                        "source {name:?}: token = {{ env = \"{env}\" }} names a variable that \
                         signs an agent in to {provider}: a server never gets an account's token; \
                         give the server a token of its own"
                    );
                }
                for arg in m.command.iter().flatten() {
                    if let Some((variable, provider)) = sets_sign_in(arg) {
                        bail!(
                            "source {name:?}: command sets {variable}, which signs an agent in \
                             to {provider}: a server never gets an account's sign-in; remove it \
                             from the command"
                        );
                    }
                }
            }
            SourceConfig::Component(c) => check_component(c)?,
        }
    }
    Ok(())
}

fn check_component(c: &ComponentConfig) -> anyhow::Result<()> {
    let name = &c.name;
    for (key, hash) in [
        ("sha256", &c.sha256),
        ("manifest_sha256", &c.manifest_sha256),
    ] {
        if let Some(h) = hash
            && !(h.len() == 64
                && h.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
        {
            bail!(
                "source {name:?}: {key} must be 64 lower-case hex digits, as `fronde check` prints it"
            );
        }
    }
    let mut origins = Vec::new();
    for a in &c.allow {
        let origin = &a.origin;
        if origins.contains(&origin) {
            bail!("source {name:?}: {origin} is in allow twice; list each origin once");
        }
        origins.push(origin);
    }
    let mut credited = Vec::new();
    for credential in &c.credentials {
        let origin = &credential.origin;
        if !origins.contains(&origin) {
            bail!(
                "source {name:?}: the credential for {origin} is for an origin not in allow; add it to allow or remove the credential"
            );
        }
        if credited.contains(&origin) {
            bail!("source {name:?}: two credentials for {origin}; keep one");
        }
        if credential.basic.is_some() == credential.bearer.is_some() {
            bail!(
                "source {name:?}: the credential for {origin} needs exactly one of basic or bearer"
            );
        }
        let secret = match (&credential.basic, &credential.bearer) {
            (Some(b), _) => &b.password,
            (_, Some(t)) => t,
            (None, None) => unreachable!("checked above"),
        };
        if let Secret::Stored { stored } = secret {
            fronde_db::secrets::check_name(stored)
                .with_context(|| format!("source {name:?}: the credential for {origin}"))?;
        }
        credited.push(origin);
    }
    Ok(())
}
