//! Codex accounts: each has its own Codex home, `CODEX_HOME`, at
//! `<data>/accounts/<account>/codex`, where Codex keeps the account's sign-in (`auth.json`) and
//! sessions, and where Fronde writes `config.toml`. An account signs in by device code, with
//! the bundled `codex login --device-auth`. Fronde never reads `auth.json`: it only checks that
//! it exists.

use anyhow::{Context, ensure};
use fronde_agent::confine::KEEP_ENV;
use fronde_agent::provider::{CODEX_MODE, Provider};
use fronde_agent::sign_in::{DeviceLogin, SignIn};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The Codex CLI's program, beside the adapter on the agent's `PATH`.
const CLI: &str = "codex";

/// The variables Fronde sets for the login program itself, which it never takes from Fronde's
/// environment.
const LOGIN_SET: [&str; 4] = ["PATH", "HOME", "TMPDIR", "CODEX_HOME"];

/// The directory of `account` under the data directory.
fn account_dir(data: &Path, account: &str) -> PathBuf {
    data.join("accounts").join(account)
}

/// The Codex home of `account`.
pub(crate) fn home(data: &Path, account: &str) -> PathBuf {
    account_dir(data, account).join("codex")
}

/// Whether Codex has a sign-in in `home`. The file is never read.
pub(crate) fn signed_in(home: &Path) -> bool {
    home.join("auth.json").is_file()
}

/// Makes the Codex home of `account` (0700 down from `accounts`) and writes its `config.toml`,
/// with the hub as an MCP server when `hub` (its `/mcp` URL) is given.
pub(crate) fn prepare(data: &Path, account: &str, hub: Option<&str>) -> anyhow::Result<PathBuf> {
    let accounts = data.join("accounts");
    let home = home(data, account);
    for dir in [&accounts, &account_dir(data, account), &home] {
        private_directory(dir)?;
    }
    fronde_fs::write_atomic(home.join("config.toml"), config_toml(hub))
        .with_context(|| format!("cannot write {}", home.join("config.toml").display()))?;
    Ok(home)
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

/// Codex's configuration for an account: the sign-in in a file of the home (no keychain), no
/// hooks, plugins, analytics, feedback upload or update check, and the hub. The token stays in
/// the agent's environment: Codex reads it from `FRONDE_HUB_TOKEN`.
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
         plugins = false\n",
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

/// The login of the Codex account `account`: `codex login --device-auth`, found on `path`, with
/// the account's Codex home and a home of its own beside it.
pub(crate) fn device_login(
    data: &Path,
    account: &str,
    path: Option<&std::ffi::OsStr>,
) -> anyhow::Result<DeviceLogin> {
    let codex_home = home(data, account);
    let scratch = account_dir(data, account).join("login");
    private_directory(&scratch)?;
    let program = path
        .into_iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join(CLI))
        .find(|candidate| fronde_agent::acp::installed(&candidate.to_string_lossy(), &[]))
        .with_context(|| {
            format!(
                "cannot find the Codex CLI `{CLI}` on the agent's PATH: run `mise run agent` in \
                 the Fronde checkout, or install @openai/codex beside the Codex adapter"
            )
        })?;
    let text = |path: &Path| {
        path.to_str()
            .map(str::to_owned)
            .with_context(|| format!("{} is not valid UTF-8", path.display()))
    };
    let mut env = vec![
        ("HOME".to_owned(), text(&scratch)?),
        ("CODEX_HOME".to_owned(), text(&codex_home)?),
        ("NO_BROWSER".to_owned(), "1".to_owned()),
    ];
    if let Some(path) = path.and_then(|path| path.to_str()) {
        env.push(("PATH".to_owned(), path.to_owned()));
    }
    // From Fronde's environment, only what an agent keeps too: the locale, the time zone,
    // proxies and certificates.
    for (name, value) in std::env::vars_os() {
        if let (Some(name), Some(value)) = (name.to_str(), value.to_str())
            && !LOGIN_SET.contains(&name)
            && KEEP_ENV.iter().any(|kept| match kept.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => *kept == name,
            })
        {
            env.push((name.to_owned(), value.to_owned()));
        }
    }
    Ok(DeviceLogin {
        program,
        args: vec!["login".to_owned(), "--device-auth".to_owned()],
        env,
        cwd: scratch,
    })
}

/// How the server signs Codex accounts in: by device code, when the account's Codex home has no
/// sign-in, or when its agent said it is signed out.
pub(crate) struct Logins {
    pub(crate) data: PathBuf,
    /// The agent's `PATH`, where the Codex CLI is.
    pub(crate) path: Option<OsString>,
    /// The hub's `/mcp` URL, as the agents reach it.
    pub(crate) hub: String,
}

impl SignIn for Logins {
    fn login(
        &self,
        provider: &'static Provider,
        account: &str,
        again: bool,
    ) -> anyhow::Result<Option<DeviceLogin>> {
        if provider.id != Provider::CODEX.id {
            return Ok(None);
        }
        let home = prepare(&self.data, account, Some(&self.hub))?;
        if !again && signed_in(&home) {
            return Ok(None);
        }
        device_login(&self.data, account, self.path.as_deref()).map(Some)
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
    let login = device_login(data, name, path.as_deref())?;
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
}
