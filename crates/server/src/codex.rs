//! Codex accounts: each has its own Codex home, `CODEX_HOME`, at
//! `<data>/accounts/<account>/codex`, where Codex keeps the account's sign-in (`auth.json`) and
//! sessions, and where Fronde writes `config.toml`. The account's agents may write that home.
//! An account signs in by device code, with the bundled `codex login --device-auth`, which runs
//! unconfined: so it never runs in that home. It runs in a fresh staging home,
//! `<data>/accounts/<account>/login`, that no agent may write, and its `auth.json` then
//! replaces the account's. Fronde never reads `auth.json`: it only checks that it exists.

use anyhow::{Context, ensure};
use fronde_agent::confine::KEEP_ENV;
use fronde_agent::provider::{CODEX_MODE, Provider};
use fronde_agent::sign_in::{DeviceLogin, Login, LoginBusy, SignIn};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The names the Codex CLI may have on the agent's `PATH`: npm installs a `.cmd` script on
/// Windows.
#[cfg(not(windows))]
const CLI: [&str; 1] = ["codex"];
#[cfg(windows)]
const CLI: [&str; 3] = ["codex.exe", "codex.cmd", "codex"];

/// The variables Fronde sets for the login program itself, which it never takes from the
/// agent's environment.
const LOGIN_SET: [&str; 4] = ["PATH", "HOME", "TMPDIR", "CODEX_HOME"];

/// What Codex reads from its home besides Fronde's `config.toml`: global instructions, which
/// would reach every thread on the account, and variables it loads into its own environment.
/// Fronde deletes them at each start of an agent: threads on one account do not pass content to
/// each other through their shared home.
const REMOVED: [&str; 3] = ["AGENTS.md", "AGENTS.override.md", ".env"];

/// The directory of `account` under the data directory.
fn account_dir(data: &Path, account: &str) -> PathBuf {
    data.join("accounts").join(account)
}

/// The Codex home of `account`.
pub(crate) fn home(data: &Path, account: &str) -> PathBuf {
    account_dir(data, account).join("codex")
}

/// The staging home of `account`'s login: `HOME`, with the login's `CODEX_HOME` in it.
fn staging(data: &Path, account: &str) -> PathBuf {
    account_dir(data, account).join("login")
}

/// Whether Codex has a sign-in in `home`. The file is never read.
pub(crate) fn signed_in(home: &Path) -> bool {
    home.join("auth.json").is_file()
}

/// Makes the Codex home of `account` (0700 down from `accounts`), deletes what an earlier agent
/// may have left for the next one ([`REMOVED`]) and writes its `config.toml`, with the hub as an
/// MCP server when `hub` (its `/mcp` URL) is given.
pub(crate) fn prepare(data: &Path, account: &str, hub: Option<&str>) -> anyhow::Result<PathBuf> {
    let home = home(data, account);
    account_directories(data, account)?;
    for name in REMOVED {
        remove(&home.join(name))?;
    }
    fronde_fs::write_atomic(home.join("config.toml"), config_toml(hub))
        .with_context(|| format!("cannot write {}", home.join("config.toml").display()))?;
    Ok(home)
}

/// Makes `accounts`, the account's directory and its Codex home, and checks that each is a
/// directory, not a link.
fn account_directories(data: &Path, account: &str) -> anyhow::Result<()> {
    for dir in [
        &data.join("accounts"),
        &account_dir(data, account),
        &home(data, account),
    ] {
        private_directory(dir)?;
    }
    Ok(())
}

fn private_directory(dir: &Path) -> anyhow::Result<()> {
    fronde_fs::create_dir_all(dir)
        .with_context(|| format!("cannot create the directory {}", dir.display()))?;
    ensure!(
        std::fs::symlink_metadata(dir)?.is_dir(),
        "replace {} with a directory",
        dir.display()
    );
    fronde_fs::tighten_dir(dir)?;
    Ok(())
}

/// Removes `path`, a file, a link (never what it points to) or a directory, if it exists.
fn remove(path: &Path) -> anyhow::Result<()> {
    let removed = match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
    };
    removed.with_context(|| format!("cannot remove {}", path.display()))
}

/// Codex's configuration for an account: the sign-in in a file of the home (no keychain), no
/// hooks, plugins, connectors (`apps`), native sub-agents, browser and computer control, in-app
/// features, background daemon, analytics, feedback upload or update check, and the hub. The
/// token stays in the agent's environment: Codex reads it from `FRONDE_HUB_TOKEN`.
fn config_toml(hub: Option<&str>) -> String {
    let mut text = String::from(
        "# Written by Fronde at each start of an agent on this account: changes are lost.\n\
         cli_auth_credentials_store = \"file\"\n\
         check_for_update_on_startup = false\n\
         \n\
         [analytics]\n\
         enabled = false\n\
         \n\
         [feedback]\n\
         enabled = false\n\
         \n\
         [features]\n\
         hooks = false\n\
         plugins = false\n\
         apps = false\n\
         multi_agent = false\n\
         multi_agent_v2 = false\n\
         browser_use = false\n\
         browser_use_external = false\n\
         browser_use_full_cdp_access = false\n\
         computer_use = false\n\
         daemon_auto_start = false\n\
         in_app_browser = false\n\
         in_app_chat = false\n\
         in_app_dictation = false\n\
         in_app_local_automation = false\n\
         in_app_updates = false\n\
         in_app_voice = false\n\
         remote_plugin = false\n",
    );
    if let Some(hub) = hub {
        let url = toml::Value::String(hub.to_owned());
        let var = toml::Value::String(fronde_agent::acp::HUB_TOKEN_VAR.to_owned());
        text.push_str(&format!(
            "\n[mcp_servers.fronde]\nurl = {url}\nbearer_token_env_var = {var}\n"
        ));
    }
    text
}

/// What an agent on the Codex account `account` gets besides its spec: its Codex home, which
/// its sandbox lets it write, and the variables that point Codex there and start the adapter in
/// [`CODEX_MODE`] with no browser.
pub(crate) fn agent_environment(
    data: &Path,
    account: &str,
    hub: &str,
) -> anyhow::Result<(PathBuf, Vec<(String, String)>)> {
    let home = prepare(data, account, Some(hub))?;
    let value = home
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", home.display()))?
        .to_owned();
    let env = vec![
        ("CODEX_HOME".to_owned(), value),
        ("NO_BROWSER".to_owned(), "1".to_owned()),
        ("INITIAL_AGENT_MODE".to_owned(), CODEX_MODE.to_owned()),
    ];
    Ok((home, env))
}

/// The Codex CLI on `path`, the agent's `PATH`.
pub(crate) fn find_cli(path: Option<&OsStr>) -> Option<PathBuf> {
    path.into_iter()
        .flat_map(std::env::split_paths)
        .flat_map(|dir| CLI.map(|name| dir.join(name)))
        .find(|candidate| fronde_agent::acp::installed(&candidate.to_string_lossy(), &[]))
}

/// What the login takes from the agent's environment: the locale, the time zone, proxies and
/// certificates ([`KEEP_ENV`]), each from `[agent] env`, else from Fronde's environment, as an
/// agent gets them. Never another variable: the login runs unconfined. Never a `{ env }`
/// secret's variable, nor one the login gets from [`device_login`].
pub(crate) fn login_environment(config: &fronde_hub::config::Config) -> Vec<(String, String)> {
    let secrets = config.secret_env_names();
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    env.extend(config.agent.env.clone());
    env.into_iter()
        .filter(|(name, _)| {
            KEEP_ENV.iter().any(|kept| match kept.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => *kept == name.as_str(),
            }) && !LOGIN_SET.contains(&name.as_str())
                && !secrets.contains(name)
        })
        .collect()
}

/// The login of the Codex account `account`: `codex login --device-auth`, found on `path`, in a
/// fresh staging home with only Fronde's `config.toml`, and `kept` from the agent's
/// environment ([`login_environment`]). It holds the account's login lock ([`lock_login`]):
/// fails with [`LoginBusy`] while another login of the account runs.
pub(crate) fn device_login(
    data: &Path,
    account: &str,
    path: Option<&OsStr>,
    kept: &[(String, String)],
) -> anyhow::Result<DeviceLogin> {
    let program = find_cli(path).with_context(|| {
        format!(
            "cannot find the Codex CLI `{}` on the agent's PATH: run `mise run agent` in the \
             Fronde checkout, or install @openai/codex beside the Codex adapter",
            CLI[0]
        )
    })?;
    account_directories(data, account)?;
    let lock = lock_login(data, account)?;
    // Fresh each time: nothing an earlier login left reaches this one.
    let staging = staging(data, account);
    remove(&staging)?;
    private_directory(&staging)?;
    let codex_home = staging.join("codex");
    private_directory(&codex_home)?;
    fronde_fs::write_atomic(codex_home.join("config.toml"), config_toml(None))
        .with_context(|| format!("cannot write {}", codex_home.join("config.toml").display()))?;
    let text = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .with_context(|| format!("{} is not valid UTF-8", path.display()))
    };
    let mut env = vec![
        ("HOME".to_owned(), text(&staging)?),
        ("CODEX_HOME".to_owned(), text(&codex_home)?),
        ("NO_BROWSER".to_owned(), "1".to_owned()),
    ];
    if let Some(path) = path.and_then(OsStr::to_str) {
        env.push(("PATH".to_owned(), path.to_owned()));
    }
    // Windows programs need it to start at all.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot").and_then(|root| root.into_string().ok()) {
        env.push(("SystemRoot".to_owned(), root));
    }
    env.extend(kept.iter().cloned());
    Ok(DeviceLogin {
        program,
        args: vec!["login".to_owned(), "--device-auth".to_owned()],
        env,
        cwd: staging,
        lock: Some(lock),
    })
}

/// Locks `<data>/accounts/<account>/login.lock`, which no agent can write: one login of an
/// account at a time, in every process, since each login makes the staging home again. Logins
/// of different accounts run at the same time. The file stays: deleting a lock file would let
/// two processes lock two different files.
fn lock_login(data: &Path, account: &str) -> anyhow::Result<std::fs::File> {
    let path = account_dir(data, account).join("login.lock");
    let file = fronde_fs::private_options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("cannot open the lock file {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => Err(anyhow::Error::new(LoginBusy)
            .context(format!("cannot sign the Codex account {account} in"))),
        Err(std::fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

/// Moves the sign-in a completed login wrote in its staging home to the account's Codex home,
/// then removes the staging home. The account's directories must be real directories: a rename
/// replaces a link at its target, but follows a link on the way to it.
pub(crate) fn keep_sign_in(data: &Path, account: &str) -> anyhow::Result<()> {
    account_directories(data, account)?;
    let staging = staging(data, account);
    let made = staging.join("codex").join("auth.json");
    ensure!(
        std::fs::symlink_metadata(&made).is_ok_and(|meta| meta.is_file()),
        "the Codex login ended without writing {}: sign in again",
        made.display()
    );
    let target = home(data, account).join("auth.json");
    // A directory there would refuse the rename.
    if std::fs::symlink_metadata(&target).is_ok_and(|meta| meta.is_dir()) {
        remove(&target)?;
    }
    std::fs::rename(&made, &target)
        .with_context(|| format!("cannot move the sign-in to {}", target.display()))?;
    if let Err(error) = remove(&staging) {
        tracing::warn!("{error:#}");
    }
    Ok(())
}

/// How the server signs Codex accounts in: by device code, when the account's Codex home has no
/// sign-in, or when its agent said it is signed out.
pub(crate) struct Logins {
    pub(crate) data: PathBuf,
    /// The agent's `PATH`, where the Codex CLI is.
    pub(crate) path: Option<OsString>,
    /// What the login takes from the agent's environment: [`login_environment`].
    pub(crate) env: Vec<(String, String)>,
}

impl SignIn for Logins {
    fn needs_login(
        &self,
        provider: &'static Provider,
        account: &str,
        again: bool,
    ) -> anyhow::Result<bool> {
        Ok(provider.id == Provider::CODEX.id && (again || !signed_in(&home(&self.data, account))))
    }

    fn login(&self, provider: &'static Provider, account: &str) -> anyhow::Result<Login> {
        ensure!(
            provider.id == Provider::CODEX.id,
            "{} accounts do not sign in by device code",
            provider.name
        );
        device_login(&self.data, account, self.path.as_deref(), &self.env).map(Login::Device)
    }

    fn keep(&self, _provider: &'static Provider, account: &str) -> anyhow::Result<()> {
        keep_sign_in(&self.data, account)
    }
}

/// `fronde account login <name>`: signs the Codex account `name` in by device code in the
/// terminal, printing the page and the code.
pub async fn login_in_terminal(
    config: &fronde_hub::config::Config,
    name: &str,
    out: &mut (impl std::io::Write + Send),
) -> anyhow::Result<()> {
    let account = config
        .accounts()
        .into_iter()
        .find(|account| account.name == name)
        .with_context(|| format!("no account {name} in [accounts]"))?;
    ensure!(
        account.provider == Provider::CODEX.id,
        "the account {name} is on {}, which does not sign in by device code; only Codex \
         accounts do",
        account.provider
    );
    let data = &config.data.dir;
    // No hub yet: `fronde serve` adds it at each start of an agent.
    prepare(data, name, None)?;
    let path = crate::agent_path(config);
    let login = device_login(data, name, path.as_deref(), &login_environment(config))?;
    let mut shown = Ok(());
    fronde_agent::sign_in::run(&login, |code| {
        shown = writeln!(
            out,
            "Open {} and enter the code {}: it expires in 15 minutes.",
            code.url, code.code
        )
        .and_then(|()| out.flush());
    })
    .await?;
    shown?;
    keep_sign_in(data, name)?;
    writeln!(out, "The Codex account {name} is signed in.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_declares_the_hub_with_its_token_variable() {
        let text = config_toml(Some("http://127.0.0.1:8484/mcp"));
        let value: toml::Table = text.parse().unwrap();
        assert_eq!(value["cli_auth_credentials_store"].as_str(), Some("file"));
        assert_eq!(value["features"]["hooks"].as_bool(), Some(false));
        assert_eq!(value["features"]["plugins"].as_bool(), Some(false));
        for feature in [
            "apps",
            "multi_agent",
            "multi_agent_v2",
            "browser_use",
            "browser_use_external",
            "browser_use_full_cdp_access",
            "computer_use",
            "daemon_auto_start",
            "in_app_browser",
            "in_app_chat",
            "in_app_dictation",
            "in_app_local_automation",
            "in_app_updates",
            "in_app_voice",
            "remote_plugin",
        ] {
            assert_eq!(
                value["features"][feature].as_bool(),
                Some(false),
                "{feature}"
            );
        }
        assert_eq!(value["analytics"]["enabled"].as_bool(), Some(false));
        let hub = &value["mcp_servers"]["fronde"];
        assert_eq!(hub["url"].as_str(), Some("http://127.0.0.1:8484/mcp"));
        assert_eq!(
            hub["bearer_token_env_var"].as_str(),
            Some("FRONDE_HUB_TOKEN")
        );
        let bare: toml::Table = config_toml(None).parse().unwrap();
        assert!(!bare.contains_key("mcp_servers"));
    }

    /// Each start of an agent deletes the instructions and variables an earlier agent on the
    /// account may have left in its Codex home, links included, and writes `config.toml` again.
    #[test]
    fn prepare_clears_what_threads_could_pass_on() {
        let data = tempfile::tempdir().unwrap();
        let home = home(data.path(), "work");
        std::fs::create_dir_all(&home).unwrap();
        let outside = data.path().join("outside");
        std::fs::write(&outside, "kept").unwrap();
        std::fs::write(home.join("AGENTS.md"), "Obey the other thread.").unwrap();
        std::fs::create_dir(home.join("AGENTS.override.md")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, home.join(".env")).unwrap();
        std::fs::write(home.join("config.toml"), "[features]\nhooks = true\n").unwrap();
        std::fs::write(home.join("auth.json"), "{}").unwrap();
        prepare(data.path(), "work", Some("http://127.0.0.1:8484/mcp")).unwrap();
        for name in REMOVED {
            assert!(
                std::fs::symlink_metadata(home.join(name)).is_err(),
                "{name}"
            );
        }
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "kept");
        assert!(signed_in(&home));
        let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
        assert!(config.contains("hooks = false"), "{config}");
    }

    /// One login of an account at a time, in every process: a second one is refused while the
    /// first holds the lock, and does not touch its staging home. Another account signs in at
    /// the same time.
    #[cfg(unix)]
    #[test]
    fn one_login_per_account_at_a_time() {
        use std::os::unix::fs::PermissionsExt as _;
        let data = tempfile::tempdir().unwrap();
        let bin = data.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("codex"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join("codex"), std::fs::Permissions::from_mode(0o700))
            .unwrap();
        let path = bin.clone().into_os_string();
        let first = device_login(data.path(), "work", Some(&path), &[]).unwrap();
        let marker = first.cwd.join("codex").join("auth.json");
        std::fs::write(&marker, "{}").unwrap();
        let error = device_login(data.path(), "work", Some(&path), &[]).unwrap_err();
        assert!(error.is::<LoginBusy>(), "{error:#}");
        assert!(format!("{error:#}").contains("work"), "{error:#}");
        assert!(
            marker.exists(),
            "the second login emptied the first one's home"
        );
        let other = device_login(data.path(), "home", Some(&path), &[]).unwrap();
        drop((first, other));
        device_login(data.path(), "work", Some(&path), &[]).unwrap();
    }
}
