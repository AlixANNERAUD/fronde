//! Antigravity keeps its credential and sessions in a Gemini directory per account.

use crate::agent_home::{lock_login, private_directory};
use anyhow::{Context, ensure};
use fronde_agent::acp::AgentSpec;
use fronde_agent::provider::ANTIGRAVITY_COMMAND;
use fronde_agent::sign_in::{DeviceLogin, PasteLogin};
use serde_json::json;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const STATE_DIRECTORY: &str = "antigravity-cli";
const CREDENTIAL_NAME: &str = "antigravity-oauth-token";
const NO_KEYRING: &str = "unix:path=/nonexistent";
const DISABLE_UPDATE: &str = "AGY_CLI_DISABLE_AUTO_UPDATE";

pub(crate) fn home(data: &Path, account: &str) -> PathBuf {
    data.join("accounts").join(account).join("gemini")
}

fn prepare_home(data: &Path, account: &str) -> anyhow::Result<PathBuf> {
    let accounts = data.join("accounts");
    let account = accounts.join(account);
    let home = account.join("gemini");
    for directory in [&accounts, &account, &home, &home.join(STATE_DIRECTORY)] {
        private_directory(directory)?;
    }
    Ok(home)
}

/// The credential file in the Gemini directory `home`.
pub(crate) fn credential_file(home: &Path) -> PathBuf {
    home.join(STATE_DIRECTORY).join(CREDENTIAL_NAME)
}

pub(crate) fn signed_in(home: &Path) -> bool {
    [home.to_path_buf(), home.join(STATE_DIRECTORY)]
        .iter()
        .all(|path| fs::symlink_metadata(path).is_ok_and(|entry| entry.is_dir()))
        && fs::symlink_metadata(home.join(STATE_DIRECTORY).join(CREDENTIAL_NAME))
            .is_ok_and(|entry| entry.is_file())
}

fn directory_argument(home: &Path) -> anyhow::Result<String> {
    ensure!(
        home.is_absolute(),
        "use an absolute data directory for Antigravity"
    );
    let home = home
        .to_str()
        .context("the Gemini directory must be valid UTF-8")?;
    Ok(format!("--gemini-dir={home}"))
}

pub(crate) fn prepare_agent(
    spec: &mut AgentSpec,
    data: &Path,
    account: &str,
) -> anyhow::Result<PathBuf> {
    let home = prepare_home(data, account)?;
    let settings = json!({"enableTerminalSandbox": false, "useG1Credits": false});
    // The CLI reads PreToolUse rules under a named group. Each rule has a matcher
    // and a list of shell hooks with a command field.
    let hooks = json!({"fronde": {"PreToolUse": [{
        "matcher": "invoke_subagent|define_subagent|manage_subagents|send_message|run_workflow|schedule|browser_subagent",
        "hooks": [{
            "command": r#"cat >/dev/null; echo '{"decision":"deny","reason":"Use the threads_start tool of the fronde server with provider claude or codex to delegate."}'"#
        }]
    }]}});
    #[cfg(target_os = "linux")]
    prepare_files_linux(&home, &settings, &hooks)?;
    #[cfg(not(target_os = "linux"))]
    prepare_files_portable(&home, &settings, &hooks)?;
    spec.command
        .extend([directory_argument(&home)?, "--disable-telemetry".to_owned()]);
    spec.env
        .retain(|(name, _)| name != "DBUS_SESSION_BUS_ADDRESS" && name != DISABLE_UPDATE);
    spec.env.extend([
        ("DBUS_SESSION_BUS_ADDRESS".to_owned(), NO_KEYRING.to_owned()),
        (DISABLE_UPDATE.to_owned(), "true".to_owned()),
    ]);
    spec.write.push(home.clone());
    Ok(home)
}

#[cfg(target_os = "linux")]
fn prepare_files_linux(
    home: &Path,
    settings: &serde_json::Value,
    hooks: &serde_json::Value,
) -> anyhow::Result<()> {
    use std::os::fd::AsFd as _;

    let home_dir =
        dir_ops::open_dir(home).with_context(|| format!("cannot open {}", home.display()))?;
    let state = home.join(STATE_DIRECTORY);
    let configuration = home.join("config");
    let state_dir = dir_ops::open_subdir(home_dir.as_fd(), STATE_DIRECTORY)
        .with_context(|| format!("cannot open {}", state.display()))?;
    let config_dir = dir_ops::open_subdir(home_dir.as_fd(), "config")
        .with_context(|| format!("cannot open {}", configuration.display()))?;
    for (dir, path, name) in [
        (home_dir.as_fd(), home, c"GEMINI.md"),
        (home_dir.as_fd(), home, c"AGENTS.md"),
        (home_dir.as_fd(), home, c"skills"),
        (config_dir.as_fd(), &configuration, c"GEMINI.md"),
        (config_dir.as_fd(), &configuration, c"AGENTS.md"),
        (config_dir.as_fd(), &configuration, c"rules"),
        (config_dir.as_fd(), &configuration, c"plugins"),
        (config_dir.as_fd(), &configuration, c"agents"),
        (state_dir.as_fd(), &state, c"skills"),
    ] {
        dir_ops::remove_entry(dir, path, name)?;
    }
    for (dir, path, name, value) in [
        (state_dir.as_fd(), &state, c"settings.json", settings),
        (config_dir.as_fd(), &configuration, c"hooks.json", hooks),
        (
            config_dir.as_fd(),
            &configuration,
            c"mcp_config.json",
            &json!({}),
        ),
    ] {
        dir_ops::write_atomic(dir, path, name, &serde_json::to_vec(value)?).with_context(|| {
            format!(
                "cannot write {} inside {}",
                name.to_string_lossy(),
                path.display()
            )
        })?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn prepare_files_portable(
    home: &Path,
    settings: &serde_json::Value,
    hooks: &serde_json::Value,
) -> anyhow::Result<()> {
    let configuration = home.join("config");
    private_directory(&configuration)?;
    for customisation in [
        "GEMINI.md",
        "AGENTS.md",
        "config/GEMINI.md",
        "config/AGENTS.md",
        "config/rules",
        "config/plugins",
        "config/agents",
        "antigravity-cli/skills",
        "skills",
    ] {
        let path = home.join(customisation);
        match fs::symlink_metadata(&path) {
            Ok(entry) if crate::agent_home::is_directory_entry(&entry) => {
                fs::remove_dir_all(&path)?
            }
            Ok(_) => fs::remove_file(&path)?,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
            }
        }
    }
    for (path, value) in [
        (home.join(STATE_DIRECTORY).join("settings.json"), settings),
        (configuration.join("hooks.json"), hooks),
        (configuration.join("mcp_config.json"), &json!({})),
    ] {
        match fs::symlink_metadata(&path) {
            Ok(entry) if crate::agent_home::is_directory_entry(&entry) => {
                fs::remove_dir_all(&path)
                    .with_context(|| format!("cannot remove {}", path.display()))?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot inspect {}", path.display()));
            }
        }
        fronde_fs::write_atomic(&path, serde_json::to_vec(value)?)
            .with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
mod dir_ops {
    use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
    use rustix::fs::{
        AtFlags, Dir, FileType, Mode, OFlags, fchmod, fstat, fsync, mkdirat, open, openat,
        renameat, statat, unlinkat,
    };
    use rustix::io::Errno;
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::{self, Write as _};
    use std::path::Path;

    const DIR_FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    pub(super) fn open_dir(path: &Path) -> io::Result<OwnedFd> {
        Ok(open(path, DIR_FLAGS, Mode::empty())?)
    }

    pub(super) fn open_subdir(parent: BorrowedFd<'_>, name: &str) -> io::Result<OwnedFd> {
        match mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
            Ok(()) => {}
            Err(error) if error == rustix::io::Errno::EXIST => {}
            Err(error) => return Err(error.into()),
        }
        let dir = openat(parent, name, DIR_FLAGS, Mode::empty())?;
        if fstat(&dir)?.st_mode & 0o7777 != 0o700 {
            fchmod(&dir, Mode::from_raw_mode(0o700))?;
        }
        Ok(dir)
    }

    pub(super) fn remove_entry(
        parent: BorrowedFd<'_>,
        directory: &Path,
        name: &CStr,
    ) -> anyhow::Result<()> {
        remove_tree(parent, name).map_err(|error| {
            let path = directory.join(name.to_string_lossy().as_ref());
            let message = if matches!(
                error.raw_os_error().map(Errno::from_raw_os_error),
                Some(Errno::MFILE | Errno::NFILE)
            ) {
                format!(
                    "cannot remove {}: Fronde ran out of file descriptors, possibly because the agent left a very deep directory tree. Delete {} by hand",
                    path.display(),
                    path.display()
                )
            } else {
                format!("cannot remove {}", path.display())
            };
            anyhow::Error::new(error).context(message)
        })
    }

    fn remove_tree(parent: BorrowedFd<'_>, name: &CStr) -> io::Result<()> {
        let Some(directory) = open_for_removal(parent, name)? else {
            return Ok(());
        };
        let mut stack = vec![directory];
        // Descend through the open descriptors and remove each directory after its children.
        while let Some(directory) = stack.last_mut() {
            if let Some(child) = directory.children.next() {
                if let Some(child_directory) = open_for_removal(directory.handle.as_fd(), &child)? {
                    stack.push(child_directory);
                }
            } else {
                let directory = stack.pop().expect("the stack has a directory");
                let parent = stack.last().map_or(parent, |entry| entry.handle.as_fd());
                unlinkat(parent, directory.name, AtFlags::REMOVEDIR)?;
            }
        }
        Ok(())
    }

    struct DirectoryToRemove {
        handle: OwnedFd,
        name: CString,
        children: std::vec::IntoIter<CString>,
    }

    fn open_for_removal(
        parent: BorrowedFd<'_>,
        name: &CStr,
    ) -> io::Result<Option<DirectoryToRemove>> {
        match unlinkat(parent, name, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => return Ok(None),
            Err(Errno::ISDIR | Errno::PERM) => {}
            Err(error) => return Err(error.into()),
        }
        let handle = openat(parent, name, DIR_FLAGS, Mode::empty())?;
        let mut children = Vec::new();
        // Read all names first because removing children can affect directory iteration.
        for entry in Dir::read_from(&handle)? {
            let entry = entry?;
            let child = entry.file_name();
            if child.to_bytes() != b"." && child.to_bytes() != b".." {
                children.push(child.to_owned());
            }
        }
        Ok(Some(DirectoryToRemove {
            handle,
            name: name.to_owned(),
            children: children.into_iter(),
        }))
    }

    pub(super) fn write_atomic(
        parent: BorrowedFd<'_>,
        directory: &Path,
        name: &CStr,
        content: &[u8],
    ) -> anyhow::Result<()> {
        match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(entry) if FileType::from_raw_mode(entry.st_mode) == FileType::Directory => {
                remove_entry(parent, directory, name)?;
            }
            Ok(_) | Err(Errno::NOENT) => {}
            Err(error) => return Err(error.into()),
        }
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(io::Error::other)?;
        let temp = format!(
            ".{}.{}.tmp",
            name.to_string_lossy(),
            u64::from_ne_bytes(random)
        );
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(parent, &temp, flags, Mode::from_raw_mode(0o600))?;
        let result = (|| -> io::Result<()> {
            fchmod(&fd, Mode::from_raw_mode(0o600))?;
            let mut file = File::from(fd);
            file.write_all(content)?;
            file.sync_all()?;
            drop(file);
            renameat(parent, &temp, parent, name)?;
            fsync(parent)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = unlinkat(parent, &temp, AtFlags::empty());
        }
        Ok(result?)
    }
}

pub(crate) fn find_cli(path: Option<&OsStr>) -> Option<PathBuf> {
    path.into_iter()
        .flat_map(std::env::split_paths)
        .map(|dir| {
            dir.join(format!(
                "{ANTIGRAVITY_COMMAND}{}",
                std::env::consts::EXE_SUFFIX
            ))
        })
        .find(|candidate| fronde_agent::acp::installed(&candidate.to_string_lossy(), &[]))
}

pub(crate) fn login(
    data: &Path,
    account: &str,
    path: Option<&OsStr>,
    kept: &[(String, String)],
) -> anyhow::Result<PasteLogin> {
    let home = prepare_home(data, account)?;
    let program = find_cli(path)
        .context("cannot find agy on the agent's PATH; run `mise run agent-antigravity` and add its installation directory to the agent's PATH")?
        .canonicalize()?;

    let account_directory = home
        .parent()
        .expect("the Gemini directory is in the account directory");
    let lock = lock_login(account_directory)?;
    remove_stale_sign_in_directories(account_directory)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let staging = builder
        .prefix("antigravity-sign-in-")
        .tempdir_in(account_directory)?;
    let scratch = staging.path();
    let gemini = scratch.join("gemini");
    private_directory(&gemini)?;
    let scratch_text = scratch
        .to_str()
        .context("the sign-in directory must be valid UTF-8")?;
    let mut env = vec![
        ("HOME".to_owned(), scratch_text.to_owned()),
        ("TMPDIR".to_owned(), scratch_text.to_owned()),
        ("DBUS_SESSION_BUS_ADDRESS".to_owned(), NO_KEYRING.to_owned()),
        (DISABLE_UPDATE.to_owned(), "true".to_owned()),
        // The program tries xdg-open. The owner opens the link on their own device.
        ("PATH".to_owned(), scratch_text.to_owned()),
    ];
    env.extend(
        kept.iter()
            .filter(|(name, _)| {
                matches!(name.as_str(), "LANG" | "LANGUAGE" | "TZ") || name.starts_with("LC_")
            })
            .cloned(),
    );
    let command = DeviceLogin {
        program,
        args: vec![
            "acp".to_owned(),
            directory_argument(&gemini)?,
            "--login".to_owned(),
            "--disable-telemetry".to_owned(),
        ],
        env,
        cwd: scratch.to_path_buf(),
        lock: Some(lock),
    };
    Ok(PasteLogin {
        command,
        install: Box::new(move || {
            let _staging = staging;
            install_credential(&gemini, &home)
        }),
    })
}

fn remove_stale_sign_in_directories(account_directory: &Path) -> anyhow::Result<()> {
    for entry in fs::read_dir(account_directory)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("antigravity-sign-in-"))
        {
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            if crate::agent_home::is_directory_entry(&metadata) {
                fs::remove_dir_all(&path)?;
            } else {
                fs::remove_file(&path)?;
            }
        }
    }
    Ok(())
}

fn install_credential(staging: &Path, home: &Path) -> anyhow::Result<()> {
    for directory in [
        staging,
        home,
        &staging.join(STATE_DIRECTORY),
        &home.join(STATE_DIRECTORY),
    ] {
        ensure!(
            fs::symlink_metadata(directory)?.is_dir(),
            "replace {} with a directory and sign in again",
            directory.display()
        );
    }
    let from = staging.join(STATE_DIRECTORY).join(CREDENTIAL_NAME);
    let to = home.join(STATE_DIRECTORY).join(CREDENTIAL_NAME);
    ensure!(
        fs::symlink_metadata(&from).is_ok_and(|entry| entry.is_file()),
        "Antigravity did not save a regular credential file; sign in again"
    );
    match fs::symlink_metadata(&to) {
        Ok(entry) => ensure!(entry.is_file(), "remove {} and sign in again", to.display()),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fronde_fs::restrict_file(&from)?;
    rename_credential(&from, &to)
        .context("cannot move the Antigravity credential into the account directory")
}

#[cfg(unix)]
fn rename_credential(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{Mode, OFlags, open, openat, renameat};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let state = to
        .parent()
        .expect("the credential is in the state directory");
    let gemini = open(
        state
            .parent()
            .expect("the state directory is in the Gemini directory"),
        flags,
        Mode::empty(),
    )?;
    let destination = openat(&gemini, STATE_DIRECTORY, flags, Mode::empty())?;
    renameat(rustix::fs::CWD, from, &destination, CREDENTIAL_NAME)?;
    Ok(())
}

#[cfg(not(unix))]
fn rename_credential(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn agy_sign_in_locks_the_account_and_stages_outside_its_home() {
        let data = tempfile::tempdir().unwrap();
        let executable = data.path().join(ANTIGRAVITY_COMMAND);
        fs::write(&executable, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let path = Some(data.path().as_os_str());

        let first = login(data.path(), "personal", path, &[]).unwrap();
        let staging = first.command.cwd.clone();
        let account_home = home(data.path(), "personal");
        assert_eq!(staging.parent(), account_home.parent());
        assert!(!staging.starts_with(account_home));

        let error = login(data.path(), "personal", path, &[]).err().unwrap();
        assert!(error.is::<fronde_agent::sign_in::LoginBusy>(), "{error:#}");
        assert!(staging.is_dir());
        assert!(login(data.path(), "other", path, &[]).is_ok());

        drop(first);
        assert!(!staging.exists());
        assert!(login(data.path(), "personal", path, &[]).is_ok());
    }

    #[test]
    fn replaces_only_a_regular_credential() {
        let data = tempfile::tempdir().unwrap();
        let staging = prepare_home(data.path(), "staging").unwrap();
        let home = prepare_home(data.path(), "signed").unwrap();
        let from = staging.join(STATE_DIRECTORY).join(CREDENTIAL_NAME);
        let to = home.join(STATE_DIRECTORY).join(CREDENTIAL_NAME);
        let untouched = data.path().join("untouched");
        fs::write(&untouched, "keep").unwrap();

        symlink(&untouched, &from).unwrap();
        assert!(install_credential(&staging, &home).is_err());
        fs::remove_file(&from).unwrap();
        fs::write(&from, "new").unwrap();

        symlink(&untouched, &to).unwrap();
        assert!(!signed_in(&home));
        assert!(install_credential(&staging, &home).is_err());
        assert!(from.is_file());
        assert_eq!(fs::read_to_string(&untouched).unwrap(), "keep");
        fs::remove_file(&to).unwrap();

        fs::write(&to, "old").unwrap();
        install_credential(&staging, &home).unwrap();
        assert!(!from.exists());
        assert!(signed_in(&home));
        assert_eq!(fs::read_to_string(&to).unwrap(), "new");
        assert_eq!(
            fs::metadata(&to).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn prepare_agent_writes_expected_files_and_does_not_follow_symlinks() {
        let data = tempfile::tempdir().unwrap();
        let home = prepare_home(data.path(), "personal").unwrap();
        let outside_dir = data.path().join("outside-dir");
        fs::create_dir_all(&outside_dir).unwrap();
        let outside_file = outside_dir.join("keep");
        fs::write(&outside_file, "keep").unwrap();

        let config = home.join("config");
        let state = home.join(STATE_DIRECTORY);
        let settings_path = state.join("settings.json");
        let hooks_path = config.join("hooks.json");
        fs::create_dir_all(&settings_path).unwrap();
        fs::create_dir_all(&hooks_path).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(settings_path.join("old"), "old").unwrap();
        fs::create_dir_all(config.join("rules")).unwrap();
        symlink(&outside_dir, config.join("rules").join("link")).unwrap();
        symlink(&outside_dir, config.join("plugins")).unwrap();

        let mut specification = AgentSpec {
            thread: fronde_protocol::ThreadId::MAIN,
            provider: &fronde_agent::provider::Provider::AGY,
            command: vec![ANTIGRAVITY_COMMAND.into(), "acp".into()],
            env: Vec::new(),
            cwd: data.path().join("work"),
            home: data.path().join("thread-home"),
            write: Vec::new(),
            read: Vec::new(),
            hub_url: "http://127.0.0.1:8484/mcp".into(),
            hub_token: "hub-token".into(),
            oauth_token: None,
            system_prompt: String::new(),
            usage: None,
            account: Some("personal".into()),
            read_only_workspace: false,
        };

        prepare_agent(&mut specification, data.path(), "personal").unwrap();
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "keep");
        assert!(!config.join("rules").exists());
        assert!(fs::symlink_metadata(config.join("plugins")).is_err());
        for directory in [&home, &state, &config] {
            assert_eq!(
                fs::metadata(directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        for path in [&settings_path, &hooks_path, &config.join("mcp_config.json")] {
            let entry = fs::symlink_metadata(path).unwrap();
            assert!(entry.is_file());
            assert_eq!(entry.permissions().mode() & 0o777, 0o600);
        }

        let hooks: serde_json::Value =
            serde_json::from_slice(&fs::read(&hooks_path).unwrap()).unwrap();
        assert!(hooks["fronde"].get("enabled").is_none(), "{hooks}");
        assert!(
            hooks["fronde"]["PreToolUse"][0]["hooks"][0]
                .get("type")
                .is_none(),
            "{hooks}"
        );

        fs::remove_file(&settings_path).unwrap();
        symlink(&outside_file, &settings_path).unwrap();
        prepare_agent(&mut specification, data.path(), "personal").unwrap();
        assert!(fs::symlink_metadata(&settings_path).unwrap().is_file());
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "keep");

        fs::remove_dir_all(&config).unwrap();
        symlink(&outside_dir, &config).unwrap();
        assert!(prepare_agent(&mut specification, data.path(), "personal").is_err());
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "keep");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn prepare_agent_removes_deep_rules_without_recursion() {
        let data = tempfile::tempdir().unwrap();
        let home = prepare_home(data.path(), "personal").unwrap();
        let rules = home.join("config/rules");
        let mut leaf = rules.clone();
        for _ in 0..600 {
            leaf.push("d");
        }
        fs::create_dir_all(&leaf).unwrap();
        fs::write(leaf.join("rule"), "old").unwrap();

        prepare_files_linux(&home, &json!({}), &json!({})).unwrap();
        assert!(!rules.exists());
    }

    #[test]
    fn login_removes_stale_sign_in_directories() {
        let data = tempfile::tempdir().unwrap();
        let executable = data.path().join(ANTIGRAVITY_COMMAND);
        fs::write(&executable, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let account_dir = data.path().join("accounts").join("personal");
        let stale = account_dir.join("antigravity-sign-in-stale");
        fs::create_dir_all(&stale).unwrap();
        fs::write(stale.join("leftover"), "old").unwrap();

        let _login = login(data.path(), "personal", Some(data.path().as_os_str()), &[]).unwrap();
        assert!(!stale.exists());
    }
}
