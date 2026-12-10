//! Files Fronde installs before it starts a thread's agent: its instructions and skills, the
//! Python module, and the directories of Codex, Antigravity and OpenCode accounts.

use crate::opencode::AgentAccount;
use anyhow::{Context, ensure};
use fronde_agent::acp::AgentSpec;
use fronde_agent::assistant::Connector;
use fronde_agent::provider::{Instructions, Provider, Skills};
use fronde_hub::memory::Core;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, ErrorKind};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

static ANTIGRAVITY_FILES: Mutex<()> = Mutex::new(());

pub(crate) fn connector(
    start: Connector,
    data: PathBuf,
    executable: &Path,
    path: Option<OsString>,
    opencode: BTreeMap<String, AgentAccount>,
) -> anyhow::Result<Connector> {
    let directory = executable
        .parent()
        .context("the fronde executable has no directory")?;
    let previous = path.as_deref().into_iter().flat_map(std::env::split_paths);
    let path = join_paths("PATH", previous.chain([directory.to_path_buf()]))?;
    let opencode = Arc::new(opencode);
    Ok(Arc::new(move |spec, resume, events| {
        let (start, data, mut spec, path) =
            (start.clone(), data.clone(), spec.clone(), path.clone());
        let opencode = opencode.clone();
        Box::pin(async move {
            let spec = tokio::task::spawn_blocking(move || {
                prepare(&mut spec, &data, path, &opencode).with_context(|| {
                    format!("cannot prepare the agent's home {}", spec.home.display())
                })?;
                Ok::<_, anyhow::Error>(spec)
            })
            .await??;
            start(&spec, resume, events).await
        })
    }))
}

fn prepare(
    spec: &mut AgentSpec,
    data: &Path,
    path: String,
    opencode: &BTreeMap<String, AgentAccount>,
) -> anyhow::Result<()> {
    if spec.provider.id == Provider::AGY.id {
        let account = spec
            .account
            .clone()
            .context("an Antigravity agent starts on an account")?;
        // Threads on the same account replace the same skills directory.
        let _files = ANTIGRAVITY_FILES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let account_home = crate::antigravity::prepare_agent(spec, data, &account)?;
        prepare_provider_files(spec, data, Some(&account_home))?;
    } else {
        prepare_provider_files(spec, data, None)?;
    }
    if spec.provider.id == Provider::CODEX.id {
        let account = spec
            .account
            .clone()
            .context("a Codex agent starts on an account")?;
        let (home, env) = crate::codex::agent_environment(data, &account, &spec.hub_url)?;
        spec.env
            .retain(|(name, _)| !env.iter().any(|(set, _)| set == name));
        spec.env.extend(env);
        spec.write.push(home);
    }
    if spec.provider.id == Provider::OPENCODE.id {
        let account = spec
            .account
            .clone()
            .context("an OpenCode agent starts on an account")?;
        let model_providers = opencode
            .get(&account)
            .with_context(|| format!("no OpenCode account {account} in [accounts]"))?;
        crate::opencode::prepare_agent(spec, data, &account, model_providers)?;
    }
    let python = spec.home.join(".fronde");
    private_directory(&python)?;
    let module = python.join("fronde.py");
    fronde_fs::write_atomic(&module, crate::PYTHON_MODULE)
        .with_context(|| format!("cannot write {}", module.display()))?;
    let hub = spec
        .hub_url
        .strip_suffix("/mcp")
        .context("the hub URL must end in /mcp")?;
    let python_path = spec
        .env
        .iter()
        .find(|(name, _)| name == "PYTHONPATH")
        .into_iter()
        .flat_map(|(_, value)| std::env::split_paths(OsStr::new(value)));
    let python_path = join_paths("PYTHONPATH", [python].into_iter().chain(python_path))?;
    spec.env.retain(|(name, _)| {
        !matches!(
            name.as_str(),
            "FRONDE_URL" | "FRONDE_SERVICES" | "PATH" | "PYTHONPATH"
        )
    });
    spec.env.extend([
        ("FRONDE_URL".to_owned(), hub.to_owned()),
        ("FRONDE_SERVICES".to_owned(), format!("{hub}/s")),
        ("PATH".to_owned(), path),
        ("PYTHONPATH".to_owned(), python_path),
    ]);
    Ok(())
}

fn join_paths(name: &str, paths: impl IntoIterator<Item = PathBuf>) -> anyhow::Result<String> {
    std::env::join_paths(paths)
        .with_context(|| format!("cannot set the agent's {name}"))?
        .into_string()
        .map_err(|_| anyhow::anyhow!("the agent's {name} must be valid UTF-8"))
}

fn prepare_provider_files(
    spec: &mut AgentSpec,
    data: &Path,
    account_home: Option<&Path>,
) -> anyhow::Result<()> {
    let Some(files) = spec.provider.home_files else {
        return Ok(());
    };

    for setting in files.settings_to_remove {
        let path = spec.home.join(setting);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot remove {}", path.display()));
            }
        }
    }

    // The system prompt holds the persona: Codex gets the rest appended to it, Claude in a
    // file, and OpenCode both in a file.
    let mut text = match files.instructions {
        Instructions::SystemPrompt | Instructions::PromptFile(_) => {
            format!("{}\n\n", spec.system_prompt.trim_end())
        }
        Instructions::File(_) => String::new(),
    };
    let core = Core::read(&data.join("memory"));
    for (name, content) in [("USER.md", core.user), ("MEMORY.md", core.memory)] {
        if !content.trim().is_empty() {
            writeln!(text, "## {name}\n{content}\n")?;
        }
    }
    writeln!(
        text,
        "From the shell, `fronde search`, `fronde run <tool> --json '…'` and the Python module `fronde` call the hub's tools as this thread."
    )?;
    writeln!(
        text,
        "For an outside service, try its official MCP server first. Next, use its official API with a token. If it publishes an API schema, register it with `fronde services schema` and use `fronde search` and `fronde describe` to find operations. Append a described gateway path directly to `$FRONDE_SERVICES`. For a private API, use `fronde services connect <service> --start <url>` with a paired browser, or ask for Copy as cURL. Use `fronde browser requests` to inspect requests from a Fronde tab. Drive pages only when no API works. Use `fronde services ls` to find origins. Call a service with `curl -H \"Authorization: Bearer $FRONDE_HUB_TOKEN\" \"$FRONDE_SERVICES/<service>/<host>/<path>\"`. Fronde adds the origin credentials. Dry-run writes, then use `fronde lease <service> --plan plan.md --max N` to request approval. Use `--bank` when you add or connect a bank."
    )?;
    writeln!(
        text,
        "The person can open any file in your working directory from the chat. To give them a document or another result, write it as a file there and name its path in your reply, relative to that directory, in backticks."
    )?;
    match files.instructions {
        Instructions::File(file) | Instructions::PromptFile(file) => {
            let instructions = spec.home.join(file);
            private_directory(instructions.parent().expect("instructions are in the home"))?;
            fronde_fs::write_atomic(&instructions, text)
                .with_context(|| format!("cannot write {}", instructions.display()))?;
        }
        Instructions::SystemPrompt => spec.system_prompt = text,
    }

    let _skills = fronde_hub::skills::lock();
    let source = data.join("skills");
    let skills = match files.skills {
        Skills::ThreadHome(path) => spec.home.join(path),
        Skills::AccountHome(path) => account_home
            .context("the account has no home directory")?
            .join(path),
    };
    private_directory(skills.parent().expect("skills are in the home"))?;
    replace_skills(&source, &skills)
        .with_context(|| format!("cannot copy {} to {}", source.display(), skills.display()))
}

/// Locks `<data>/accounts/<account>/login.lock`, which no agent can write: one login of an
/// account at a time across server and terminal processes. Keep the file so all processes
/// lock the same file.
pub(crate) fn lock_login(account_directory: &Path) -> anyhow::Result<std::fs::File> {
    let path = account_directory.join("login.lock");
    let file = fronde_fs::private_options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("cannot open the lock file {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err(anyhow::Error::new(fronde_agent::sign_in::LoginBusy)
                .context(format!("cannot lock {}", path.display())))
        }
        Err(std::fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("cannot lock {}", path.display()))
        }
    }
}

pub(crate) fn private_directory(path: &Path) -> anyhow::Result<()> {
    fronde_fs::create_dir_all(path)?;
    // The agent can edit its home. A redirected path could point outside it.
    ensure!(
        fs::symlink_metadata(path)?.is_dir(),
        "replace {} with a directory",
        path.display()
    );
    fronde_fs::tighten_dir(path)?;
    Ok(())
}

fn replace_skills(source: &Path, destination: &Path) -> io::Result<()> {
    match fs::symlink_metadata(destination) {
        Ok(entry) if is_directory_entry(&entry) => fs::remove_dir_all(destination)?,
        Ok(_) => fs::remove_file(destination)?,
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    match fs::read_dir(source) {
        Ok(entries) => copy_skills(entries, destination),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn is_directory_entry(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt as _;
        metadata.is_dir() || metadata.file_type().is_symlink_dir()
    }
    #[cfg(not(windows))]
    metadata.is_dir()
}

fn copy_skills(entries: fs::ReadDir, destination: &Path) -> io::Result<()> {
    fronde_fs::create_dir_all(destination)?;
    for entry in entries {
        let entry = entry?;
        if entry.file_name() == ".git" {
            continue;
        }
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_skills(fs::read_dir(entry.path())?, &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
            #[cfg(unix)]
            {
                let executable = entry.metadata()?.permissions().mode() & 0o111 != 0;
                let mode = if executable { 0o700 } else { 0o600 };
                fs::set_permissions(&target, fs::Permissions::from_mode(mode))?;
            }
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn refuses_a_link_in_place_of_the_claude_directory() {
        let directory = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let claude = directory.path().join(".claude");
        symlink(outside.path(), &claude).unwrap();

        let error = private_directory(&claude).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("replace {} with a directory", claude.display())
        );
    }
}
