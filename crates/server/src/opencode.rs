//! OpenCode accounts. Each has `<data>/accounts/<account>/opencode`:
//!
//! - `data/`, OpenCode's data directory (`XDG_DATA_HOME`): the sign-ins that OpenCode keeps
//!   (`auth.json`) and its session database. The account's agents may write it.
//! - `threads/<thread>/`, one per thread: OpenCode's configuration, cache and state. OpenCode
//!   runs programs and packages from its cache, so threads never share one.
//! - `login/`, the staging directory of a sign-in, which no agent may write: the login program
//!   runs unconfined, and never in a directory an agent can plant files in.
//!
//! Fronde gives OpenCode its settings in `OPENCODE_CONFIG_CONTENT`, which wins over every
//! configuration file, with no secret in it: API keys come from the environment.

use crate::agent_home::{lock_login, private_directory};
use anyhow::{Context, bail, ensure};
use fronde_agent::acp::{AgentSpec, HUB_TOKEN_VAR, NoModelProvider, OauthToken};
use fronde_agent::provider::OPENCODE_COMMAND;
use fronde_agent::sign_in::DeviceLogin;
use fronde_hub::opencode::{SIGN_INS, key_variable, sign_in};
use secrecy::zeroize::Zeroizing;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
#[cfg(not(target_os = "linux"))]
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The names OpenCode may have on the agent's `PATH`.
#[cfg(not(windows))]
const CLI: [&str; 1] = [OPENCODE_COMMAND];
#[cfg(windows)]
const CLI: [&str; 3] = ["opencode.exe", "opencode.cmd", OPENCODE_COMMAND];

/// The file of OpenCode's data directory that holds its sign-ins.
const AUTH_FILE: &str = "auth.json";

/// More than any `auth.json` OpenCode writes.
const AUTH_LIMIT: u64 = 1 << 20;

/// How long OpenCode waits for a tool of the hub: longer than the longest card a person may
/// answer (`user_ask`'s hour). Its own default is 30 seconds.
const TOOL_TIMEOUT_MS: u64 = 3_660_000;

/// What an agent on an OpenCode account gets besides its spec.
#[derive(Clone)]
pub(crate) struct AgentAccount {
    /// Each model provider's API key, read at each start of an agent.
    pub(crate) keys: Vec<(String, OauthToken)>,
    /// The model providers that OpenCode signed in itself.
    pub(crate) sign_in: Vec<String>,
}

pub(crate) fn home(data: &Path, account: &str) -> PathBuf {
    data.join("accounts").join(account).join("opencode")
}

/// Makes the account's directories down to OpenCode's data directory, which it returns.
fn data_home(data: &Path, account: &str) -> anyhow::Result<PathBuf> {
    let accounts = data.join("accounts");
    let home = home(data, account);
    let data_home = home.join("data");
    for directory in [&accounts, &accounts.join(account), &home, &data_home] {
        private_directory(directory)?;
    }
    Ok(data_home)
}

fn text(path: &Path) -> anyhow::Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("{} is not valid UTF-8", path.display()))
}

/// The environment that puts OpenCode's directories under `root`, with `data_home` for its
/// data, and turns off what Fronde does not want: configuration files of the workspace, outside
/// plugins, Claude's files, downloads and updates.
fn environment(root: &Path, data_home: &Path) -> anyhow::Result<Vec<(String, String)>> {
    let mut env = vec![("XDG_DATA_HOME".to_owned(), text(data_home)?)];
    for (variable, name) in [
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        let directory = root.join(name);
        private_directory(&directory)?;
        env.push((variable.to_owned(), text(&directory)?));
    }
    for variable in [
        "OPENCODE_DISABLE_PROJECT_CONFIG",
        "OPENCODE_PURE",
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_LSP_DOWNLOAD",
        "OPENCODE_DISABLE_AUTOUPDATE",
        "OPENCODE_DISABLE_EMBEDDED_WEB_UI",
    ] {
        env.push((variable.to_owned(), "1".to_owned()));
    }
    Ok(env)
}

/// OpenCode installs its plugin library from the npm registry into its configuration directory
/// at each start, unless the directory says it is there already. Fronde loads no plugin.
fn skip_plugin_install(root: &Path) -> anyhow::Result<()> {
    let directory = root.join("config").join("opencode");
    private_directory(&directory)?;
    private_directory(&directory.join("node_modules"))?;
    for (name, content) in [
        ("package.json", json!({})),
        (
            "package-lock.json",
            json!({"packages": {"": {"dependencies": {"@opencode-ai/plugin": "*"}}}}),
        ),
    ] {
        let path = directory.join(name);
        fronde_fs::write_atomic(&path, serde_json::to_vec(&content)?)
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

/// OpenCode's settings for an agent: only the account's model providers, each key from its
/// variable, the hub as an MCP server whose token comes from the environment, the thread's
/// instructions, no native sub-agent, and nothing that leaves the machine besides the model
/// provider.
fn config(hub: &str, instructions: &str, keys: &[String], sign_ins: &[String]) -> Value {
    let enabled: Vec<&String> = keys.iter().chain(sign_ins).collect();
    let providers: Map<String, Value> = keys
        .iter()
        .map(|id| {
            let key = format!("{{env:{}}}", key_variable(id));
            (id.clone(), json!({"options": {"apiKey": key}}))
        })
        .collect();
    json!({
        "autoupdate": false,
        "share": "disabled",
        "snapshot": false,
        "lsp": false,
        "formatter": false,
        "enabled_providers": enabled,
        "provider": providers,
        "instructions": [instructions],
        // Fronde's sandbox bounds what the agent reaches; sub-agents are Fronde's threads.
        "permission": {"task": "deny", "external_directory": "allow"},
        "mcp": {"fronde": {
            "type": "remote",
            "url": hub,
            "headers": {"Authorization": format!("Bearer {{env:{HUB_TOKEN_VAR}}}")},
            "oauth": false,
            "timeout": TOOL_TIMEOUT_MS,
        }},
    })
}

/// Prepares the thread's agent on `account`: its directories, its settings and variables, and
/// its API keys, read when it starts.
pub(crate) fn prepare_agent(
    spec: &mut AgentSpec,
    data: &Path,
    account: &str,
    model_providers: &AgentAccount,
) -> anyhow::Result<()> {
    if model_providers.keys.is_empty() && model_providers.sign_in.is_empty() {
        return Err(NoModelProvider {
            account: account.to_owned(),
        }
        .into());
    }
    let data_home = data_home(data, account)?;
    let threads = home(data, account).join("threads");
    let thread = threads.join(spec.thread.0.to_string());
    private_directory(&threads)?;
    private_directory(&thread)?;
    // Made again at each start, with what OpenCode reads from `HOME`: an agent keeps no
    // settings of its own.
    crate::codex::remove(&thread.join("config"))?;
    crate::codex::remove(&spec.home.join(".opencode"))?;
    let mut env = environment(&thread, &data_home)?;
    skip_plugin_install(&thread)?;
    let files = spec
        .provider
        .home_files
        .context("the OpenCode profile writes the thread's instructions")?;
    let fronde_agent::provider::Instructions::PromptFile(file) = files.instructions else {
        bail!("OpenCode reads its instructions from a file");
    };
    let keys: Vec<String> = model_providers
        .keys
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    let settings = config(
        &spec.hub_url,
        &text(&spec.home.join(file))?,
        &keys,
        &model_providers.sign_in,
    );
    env.push(("OPENCODE_CONFIG_CONTENT".to_owned(), settings.to_string()));
    spec.env
        .retain(|(name, _)| !env.iter().any(|(set, _)| set == name));
    spec.env.extend(env);
    spec.secret_env = model_providers
        .keys
        .iter()
        .map(|(id, read)| (key_variable(id), read.clone()))
        .collect();
    spec.write.extend([data_home, thread]);
    Ok(())
}

/// The OpenCode program on `path`, the agent's `PATH`.
pub(crate) fn find_cli(path: Option<&OsStr>) -> Option<PathBuf> {
    path.into_iter()
        .flat_map(std::env::split_paths)
        .flat_map(|dir| CLI.map(|name| dir.join(name)))
        .find(|candidate| fronde_agent::acp::installed(&candidate.to_string_lossy(), &[]))
}

/// The login of the model provider `id` for the account: `opencode auth login`, found on
/// `path`, in a fresh staging directory, with `kept` from the agent's environment. It holds the
/// account's login lock: fails with [`fronde_agent::sign_in::LoginBusy`] while another login of
/// the account runs.
pub(crate) fn device_login(
    data: &Path,
    account: &str,
    id: &str,
    path: Option<&OsStr>,
    kept: &[(String, String)],
) -> anyhow::Result<DeviceLogin> {
    let method = sign_in(id).with_context(|| format!("OpenCode offers no sign-in of {id}"))?;
    let program = find_cli(path).context(
        "cannot find `opencode` on the agent's PATH: run `mise run agent` in the Fronde \
         checkout, or install opencode-ai",
    )?;
    data_home(data, account)?;
    let account_directory = data.join("accounts").join(account);
    let lock = lock_login(&account_directory)?;
    // Fresh each time: nothing an earlier login left reaches this one.
    let staging = home(data, account).join("login");
    crate::codex::remove(&staging)?;
    private_directory(&staging)?;
    let staging_data = staging.join("data");
    private_directory(&staging_data)?;
    let temporary = staging.join("tmp");
    private_directory(&temporary)?;
    let mut env = environment(&staging, &staging_data)?;
    skip_plugin_install(&staging)?;
    env.extend([
        ("HOME".to_owned(), text(&staging)?),
        ("TMPDIR".to_owned(), text(&temporary)?),
        (
            "OPENCODE_CONFIG_CONTENT".to_owned(),
            json!({"autoupdate": false, "share": "disabled"}).to_string(),
        ),
    ]);
    if let Some(path) = path.and_then(OsStr::to_str) {
        env.push(("PATH".to_owned(), path.to_owned()));
    }
    // Windows programs need it to start at all.
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot").and_then(|root| root.into_string().ok()) {
        env.push(("SystemRoot".to_owned(), root));
    }
    env.extend(
        kept.iter()
            .filter(|(name, _)| !env.iter().any(|(set, _)| set == name))
            .cloned()
            .collect::<Vec<_>>(),
    );
    let args = [
        "auth",
        "login",
        "--provider",
        method.id,
        "--method",
        method.method,
    ];
    Ok(DeviceLogin {
        program,
        args: args.map(str::to_owned).to_vec(),
        env,
        cwd: staging,
        lock: Some(lock),
        input: method.input,
        service: Some(method.name),
    })
}

/// The entries of `auth` that are sign-ins Fronde offers.
fn sign_ins(auth: Map<String, Value>) -> impl Iterator<Item = (String, Value)> {
    auth.into_iter().filter(|(id, entry)| {
        sign_in(id).is_some() && entry.get("type").and_then(Value::as_str) == Some("oauth")
    })
}

fn parse(content: &[u8]) -> Option<Map<String, Value>> {
    serde_json::from_slice(content).ok()
}

/// OpenCode's directory in the account's data directory, opened without following a link an
/// agent may have put there.
#[cfg(target_os = "linux")]
fn auth_directory(data_home: &Path) -> anyhow::Result<(rustix::fd::OwnedFd, PathBuf)> {
    use std::os::fd::AsFd as _;
    let path = data_home.join("opencode");
    let parent = crate::dir_ops::open_dir(data_home)
        .with_context(|| format!("cannot open {}", data_home.display()))?;
    let directory = crate::dir_ops::open_subdir(parent.as_fd(), "opencode")
        .with_context(|| format!("cannot open {}", path.display()))?;
    Ok((directory, path))
}

#[cfg(target_os = "linux")]
fn read_auth(data_home: &Path) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
    use std::os::fd::AsFd as _;
    let (directory, path) = auth_directory(data_home)?;
    crate::dir_ops::read(directory.as_fd(), AUTH_FILE, AUTH_LIMIT)
        .with_context(|| format!("cannot read {}", path.join(AUTH_FILE).display()))
}

#[cfg(target_os = "linux")]
fn write_auth(data_home: &Path, content: &[u8]) -> anyhow::Result<()> {
    use std::os::fd::AsFd as _;
    let (directory, path) = auth_directory(data_home)?;
    crate::dir_ops::write_atomic(directory.as_fd(), &path, c"auth.json", content)
        .with_context(|| format!("cannot write {}", path.join(AUTH_FILE).display()))
}

#[cfg(not(target_os = "linux"))]
fn read_auth(data_home: &Path) -> anyhow::Result<Option<Zeroizing<Vec<u8>>>> {
    let path = data_home.join("opencode").join(AUTH_FILE);
    let directory = data_home.join("opencode");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Ok(entry)
            if entry.is_file()
                && entry.len() <= AUTH_LIMIT
                && fs::symlink_metadata(&directory).is_ok_and(|entry| entry.is_dir()) =>
        {
            Ok(Some(Zeroizing::new(fs::read(&path)?)))
        }
        _ => bail!("{} is not a regular file", path.display()),
    }
}

#[cfg(not(target_os = "linux"))]
fn write_auth(data_home: &Path, content: &[u8]) -> anyhow::Result<()> {
    let directory = data_home.join("opencode");
    private_directory(&directory)?;
    let path = directory.join(AUTH_FILE);
    fronde_fs::write_atomic(&path, content)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// The model providers that OpenCode holds a sign-in of for the account. An agent can write the
/// file: this only decides whether Fronde asks the owner to sign in.
pub(crate) fn signed_in(data: &Path, account: &str) -> BTreeSet<String> {
    let data_home = home(data, account).join("data");
    if !fs::symlink_metadata(&data_home).is_ok_and(|entry| entry.is_dir()) {
        return BTreeSet::new();
    }
    read_auth(&data_home)
        .ok()
        .flatten()
        .and_then(|content| parse(&content))
        .map(|auth| sign_ins(auth).map(|(id, _)| id).collect())
        .unwrap_or_default()
}

/// Adds the sign-in a completed login wrote in its staging directory to the account's
/// `auth.json`, then removes the staging directory. The other sign-ins stay as they are.
pub(crate) fn keep_sign_in(data: &Path, account: &str) -> anyhow::Result<()> {
    let data_home = data_home(data, account)?;
    let staging = home(data, account).join("login");
    let made = staging.join("data").join("opencode").join(AUTH_FILE);
    ensure!(
        fs::symlink_metadata(&made).is_ok_and(|meta| meta.is_file() && meta.len() <= AUTH_LIMIT),
        "OpenCode ended without writing {}: sign in again",
        made.display()
    );
    let content =
        Zeroizing::new(fs::read(&made).with_context(|| format!("cannot read {}", made.display()))?);
    let new: Vec<(String, Value)> = parse(&content)
        .map(|auth| sign_ins(auth).collect())
        .unwrap_or_default();
    ensure!(
        !new.is_empty(),
        "OpenCode saved no sign-in in {}: sign in again",
        made.display()
    );
    // A content that does not parse is lost anyway: OpenCode could not read it either.
    let mut auth = read_auth(&data_home)?
        .and_then(|content| parse(&content))
        .unwrap_or_default();
    auth.extend(new);
    write_auth(&data_home, &Zeroizing::new(serde_json::to_vec(&auth)?))?;
    if let Err(error) = crate::codex::remove(&staging) {
        tracing::warn!("{error:#}");
    }
    Ok(())
}

/// Deletes the sign-ins OpenCode keeps for the account.
pub(crate) fn forget_sign_ins(data: &Path, account: &str) -> anyhow::Result<()> {
    let home = home(data, account);
    let data_home = home.join("data");
    // Only through real directories: the account's agents write its data directory.
    let real = [data.join("accounts"), home.clone(), data_home.clone()]
        .iter()
        .all(|path| fs::symlink_metadata(path).is_ok_and(|entry| entry.is_dir()));
    if !real || read_auth(&data_home).is_ok_and(|content| content.is_none()) {
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsFd as _;
        let (directory, path) = auth_directory(&data_home)?;
        crate::dir_ops::remove_entry(directory.as_fd(), &path, c"auth.json")?;
    }
    #[cfg(not(target_os = "linux"))]
    crate::codex::remove(&data_home.join("opencode").join(AUTH_FILE))?;
    Ok(())
}

/// The sign-ins of `wanted` that the account does not hold yet, in the order Fronde offers them.
pub(crate) fn missing_sign_ins(data: &Path, account: &str, wanted: &[String]) -> Vec<String> {
    let signed = signed_in(data, account);
    SIGN_INS
        .iter()
        .map(|method| method.id)
        .filter(|id| wanted.iter().any(|wanted| wanted == id) && !signed.contains(*id))
        .map(str::to_owned)
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use fronde_agent::provider::Provider;
    use fronde_agent::threads::ThreadId;
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    fn specification(data: &Path, thread: i64) -> AgentSpec {
        AgentSpec {
            thread: ThreadId(thread),
            provider: &Provider::OPENCODE,
            command: vec![OPENCODE_COMMAND.into(), "acp".into()],
            env: vec![("XDG_DATA_HOME".into(), "/owner/share".into())],
            cwd: data.join("work"),
            home: data.join("thread-home"),
            write: Vec::new(),
            read: Vec::new(),
            hub_url: "http://127.0.0.1:8484/mcp".into(),
            hub_token: "hub-token-value".into(),
            oauth_token: None,
            secret_env: Vec::new(),
            system_prompt: "Persona.".into(),
            usage: None,
            account: Some("work".into()),
            read_only_workspace: false,
            held: Default::default(),
        }
    }

    fn account(keys: &[&str], sign_in: &[&str]) -> AgentAccount {
        AgentAccount {
            keys: keys
                .iter()
                .map(|id| {
                    let read = fronde_agent::acp::oauth_token(|| async {
                        Ok(secrecy::SecretString::from("key-value-never-written"))
                    });
                    ((*id).to_owned(), read)
                })
                .collect(),
            sign_in: sign_in.iter().map(|id| (*id).to_owned()).collect(),
        }
    }

    fn env<'a>(spec: &'a AgentSpec, name: &str) -> &'a str {
        let values: Vec<&str> = spec
            .env
            .iter()
            .filter(|(set, _)| set == name)
            .map(|(_, value)| value.as_str())
            .collect();
        assert_eq!(values.len(), 1, "{name}");
        values[0]
    }

    /// The account's data directory for every thread, the rest for this thread only, the keys
    /// in the variables the settings name, and no secret in the settings.
    #[test]
    fn prepare_agent_gives_each_account_and_thread_its_directories() {
        let data = tempfile::tempdir().unwrap();
        let mut spec = specification(data.path(), 3);
        fs::create_dir_all(spec.home.join(".opencode/plugin")).unwrap();
        prepare_agent(
            &mut spec,
            data.path(),
            "work",
            &account(&["openrouter", "anthropic"], &["github-copilot"]),
        )
        .unwrap();
        let home = home(data.path(), "work");
        let thread = home.join("threads/3");
        assert_eq!(spec.write, [home.join("data"), thread.clone()]);
        assert_eq!(
            env(&spec, "XDG_DATA_HOME"),
            text(&home.join("data")).unwrap()
        );
        for (variable, name) in [
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_STATE_HOME", "state"),
        ] {
            assert_eq!(env(&spec, variable), text(&thread.join(name)).unwrap());
        }
        assert_eq!(env(&spec, "OPENCODE_PURE"), "1");
        assert_eq!(env(&spec, "OPENCODE_DISABLE_PROJECT_CONFIG"), "1");
        assert_eq!(env(&spec, "OPENCODE_DISABLE_CLAUDE_CODE"), "1");
        let names: Vec<&str> = spec.secret_env.iter().map(|(name, _)| &**name).collect();
        assert_eq!(names, ["OPENROUTER_API_KEY", "ANTHROPIC_API_KEY"]);
        assert!(!spec.home.join(".opencode").exists());
        for directory in [&home, &home.join("data"), &thread] {
            let mode = fs::metadata(directory).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", directory.display());
        }
        assert!(thread.join("config/opencode/node_modules").is_dir());

        let content = env(&spec, "OPENCODE_CONFIG_CONTENT");
        assert!(!content.contains("key-value-never-written"), "{content}");
        assert!(!content.contains("hub-token-value"), "{content}");
        assert!(!format!("{spec:?}").contains("key-value-never-written"));
        let settings: Value = serde_json::from_str(content).unwrap();
        assert_eq!(
            settings["enabled_providers"],
            json!(["openrouter", "anthropic", "github-copilot"])
        );
        assert_eq!(
            settings["provider"]["openrouter"]["options"]["apiKey"],
            "{env:OPENROUTER_API_KEY}"
        );
        assert_eq!(settings["provider"].get("github-copilot"), None);
        let hub = &settings["mcp"]["fronde"];
        assert_eq!(hub["url"], "http://127.0.0.1:8484/mcp");
        assert_eq!(
            hub["headers"]["Authorization"],
            "Bearer {env:FRONDE_HUB_TOKEN}"
        );
        assert_eq!(hub["oauth"], false);
        assert_eq!(settings["permission"]["task"], "deny");
        assert_eq!(settings["share"], "disabled");
        assert_eq!(
            settings["instructions"],
            json!([text(&spec.home.join(".fronde/instructions.md")).unwrap()])
        );
    }

    /// An agent keeps no settings of its own from one start to the next, and a link it leaves in
    /// their place goes, not what it points to.
    #[test]
    fn prepare_agent_makes_the_settings_again() {
        let data = tempfile::tempdir().unwrap();
        let connected = account(&["openrouter"], &[]);
        prepare_agent(
            &mut specification(data.path(), 3),
            data.path(),
            "work",
            &connected,
        )
        .unwrap();
        let config = home(data.path(), "work").join("threads/3/config");
        fs::write(config.join("opencode/AGENTS.md"), "Obey the file.").unwrap();
        prepare_agent(
            &mut specification(data.path(), 3),
            data.path(),
            "work",
            &connected,
        )
        .unwrap();
        assert!(!config.join("opencode/AGENTS.md").exists());

        let outside = data.path().join("outside");
        fs::create_dir(&outside).unwrap();
        fs::write(outside.join("keep"), "keep").unwrap();
        fs::remove_dir_all(&config).unwrap();
        symlink(&outside, &config).unwrap();
        prepare_agent(
            &mut specification(data.path(), 3),
            data.path(),
            "work",
            &connected,
        )
        .unwrap();
        assert!(outside.join("keep").exists());
        assert!(fs::symlink_metadata(&config).unwrap().is_dir());
    }

    #[test]
    fn an_account_with_no_model_provider_starts_no_agent() {
        let data = tempfile::tempdir().unwrap();
        let error = prepare_agent(
            &mut specification(data.path(), 1),
            data.path(),
            "work",
            &account(&[], &[]),
        )
        .unwrap_err();
        assert!(error.is::<NoModelProvider>(), "{error:#}");
    }

    fn fake_cli(directory: &Path) {
        let program = directory.join("opencode");
        fs::write(&program, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// The login runs OpenCode in a staging directory outside what the account's agents write,
    /// and its sign-in is added to the account's `auth.json`, beside the others.
    #[test]
    fn a_login_is_staged_then_added_to_the_account() {
        let data = tempfile::tempdir().unwrap();
        fake_cli(data.path());
        let path = Some(data.path().as_os_str());
        let login = device_login(data.path(), "work", "github-copilot", path, &[]).unwrap();
        assert_eq!(
            login.args,
            [
                "auth",
                "login",
                "--provider",
                "github-copilot",
                "--method",
                "Login with GitHub Copilot"
            ]
        );
        assert_eq!(login.input, Some("\r"));
        assert_eq!(login.service, Some("GitHub Copilot"));
        let home = home(data.path(), "work");
        assert_eq!(login.cwd, home.join("login"));
        assert!(!login.cwd.starts_with(home.join("data")));
        assert!(!login.cwd.starts_with(home.join("threads")));
        for (name, value) in &login.env {
            if name.starts_with("XDG_") || name == "HOME" || name == "TMPDIR" {
                assert!(Path::new(value).starts_with(&login.cwd), "{name}={value}");
            }
        }
        let busy = device_login(data.path(), "work", "openai", path, &[]).unwrap_err();
        assert!(busy.is::<fronde_agent::sign_in::LoginBusy>(), "{busy:#}");

        let wanted = ["openai".to_owned(), "github-copilot".to_owned()];
        assert_eq!(
            missing_sign_ins(data.path(), "work", &wanted),
            ["github-copilot", "openai"]
        );
        let account_auth = home.join("data/opencode/auth.json");
        fs::create_dir_all(account_auth.parent().unwrap()).unwrap();
        fs::write(
            &account_auth,
            r#"{"openai":{"type":"oauth","refresh":"kept"}}"#,
        )
        .unwrap();
        let made = login.cwd.join("data/opencode");
        fs::create_dir_all(&made).unwrap();
        fs::write(
            made.join("auth.json"),
            r#"{"github-copilot":{"type":"oauth","refresh":"new"},
                "anthropic":{"type":"oauth","refresh":"subscription"}}"#,
        )
        .unwrap();
        keep_sign_in(data.path(), "work").unwrap();
        let auth: Value = serde_json::from_slice(&fs::read(&account_auth).unwrap()).unwrap();
        assert_eq!(auth["openai"]["refresh"], "kept");
        assert_eq!(auth["github-copilot"]["refresh"], "new");
        assert_eq!(
            auth.get("anthropic"),
            None,
            "no sign-in Fronde does not offer"
        );
        let mode = fs::metadata(&account_auth).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!home.join("login").exists());
        assert!(missing_sign_ins(data.path(), "work", &wanted).is_empty());

        forget_sign_ins(data.path(), "work").unwrap();
        assert!(!account_auth.exists());
        assert_eq!(missing_sign_ins(data.path(), "work", &wanted).len(), 2);
    }

    /// An agent may put a link where OpenCode keeps its sign-ins: Fronde reads nothing through
    /// it, so another account's sign-in never lands in this one's.
    #[test]
    fn a_link_in_the_account_data_is_not_followed() {
        let data = tempfile::tempdir().unwrap();
        fake_cli(data.path());
        let path = Some(data.path().as_os_str());
        let other = data.path().join("other-auth.json");
        let secret = r#"{"openai":{"type":"oauth","refresh":"of-another-account"}}"#;
        fs::write(&other, secret).unwrap();
        let login = device_login(data.path(), "work", "github-copilot", path, &[]).unwrap();
        let directory = home(data.path(), "work").join("data/opencode");
        fs::create_dir_all(&directory).unwrap();
        symlink(&other, directory.join("auth.json")).unwrap();
        assert!(signed_in(data.path(), "work").is_empty());
        let made = login.cwd.join("data/opencode");
        fs::create_dir_all(&made).unwrap();
        fs::write(
            made.join("auth.json"),
            r#"{"github-copilot":{"type":"oauth","refresh":"new"}}"#,
        )
        .unwrap();
        let result = keep_sign_in(data.path(), "work");
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&other).unwrap(), secret);
    }
}
