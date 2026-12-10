//! What the application prepares before its node starts: the first launch, the directory it
//! keeps, and what it changes in the node's configuration for its own window.

use anyhow::{Context as _, ensure};
use fronde_hub::config::{Config, PythonConfig};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};

/// The application's own directory, in the platform's data directory beside the node's data
/// `data`: its configuration, secrets and master key, out of the data directory so that a backup
/// of the data holds no key.
pub fn directory(data: &Path) -> PathBuf {
    data.with_file_name("fronde-desktop")
}

/// Makes `path` a directory of its owner alone: created with mode 0700, tightened when it was open
/// to others, and refused when it is a link, which would put its files elsewhere.
pub fn private_directory(path: &Path) -> anyhow::Result<()> {
    let created = fronde_hub::private::create_dir_all(path);
    ensure!(
        !fs::symlink_metadata(path).is_ok_and(|metadata| !metadata.is_dir()),
        "{} is a link or a file, not a directory: remove it, then start Fronde again",
        path.display()
    );
    created.with_context(|| format!("cannot create {}", path.display()))?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        trusted(parent, rustix::process::geteuid().as_raw(), 0)?;
    }
    fronde_hub::private::tighten_dir(path)
        .with_context(|| format!("cannot restrict {}", path.display()))
}

/// Refuses `path` when another user can change a directory on the way to it: that user could then
/// move the private directory aside and put a link to their own in its place. Each directory,
/// through the links too, must belong to root or to `user` and be writable by no one else, unless
/// it is sticky like `/tmp`, where others cannot move what is not theirs. The user's primary group
/// may write: it is assumed to be the user's own, as on Debian.
#[cfg(unix)]
fn trusted(path: &Path, user: u32, links: u8) -> anyhow::Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    ensure!(
        path.is_absolute(),
        "{} is not an absolute path",
        path.display()
    );
    ensure!(links < 40, "{} goes through too many links", path.display());
    let mut walked = PathBuf::new();
    for component in path.components() {
        walked.push(component);
        let metadata = fs::symlink_metadata(&walked)
            .with_context(|| format!("cannot read {}", walked.display()))?;
        if metadata.file_type().is_symlink() {
            // The link itself cannot change: only the directory that holds it, checked already.
            let target = fs::read_link(&walked)
                .with_context(|| format!("cannot read {}", walked.display()))?;
            let parent = walked.parent().unwrap_or(Path::new("/"));
            trusted(&parent.join(target), user, links + 1)?;
            continue;
        }
        let mode = metadata.mode();
        let owner = metadata.uid() == 0 || metadata.uid() == user;
        // With a umask of 002, a group of the user's own (Debian gives each user one) can write.
        let group = mode & 0o020 != 0 && metadata.gid() != rustix::process::getegid().as_raw();
        let writable = (group || mode & 0o002 != 0) && mode & 0o1000 == 0;
        ensure!(
            owner && !writable,
            "another user can change {}: make it yours and run chmod go-w on it, or set \
             XDG_DATA_HOME to a directory of yours, then start Fronde again",
            walked.display()
        );
    }
    Ok(())
}

/// Closes to others `default`, the directory where Tauri puts the storage of a window that has
/// none of its own. An earlier build left in it the cookies that signed the window in, which are
/// removed.
pub fn close_default_storage(default: &Path) -> anyhow::Result<()> {
    private_directory(default)?;
    let cookies = default.join("cookies");
    match fs::remove_file(&cookies) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(error).with_context(|| format!("cannot remove {}", cookies.display()))
        }
        _ => Ok(()),
    }
}

/// The node's configuration in `directory`, written as `fronde init` writes it on the first
/// launch, with the data in the platform's data directory. A later launch keeps it as it is.
pub fn configuration(directory: &Path, user: &str, timezone: &str) -> anyhow::Result<PathBuf> {
    let config = directory.join("fronde.toml");
    if !config.exists() {
        fronde::init::init(&fronde::init::Init {
            config: &config,
            force: false,
            user,
            timezone,
            adapter: None,
        })
        .with_context(|| {
            format!(
                "cannot create the node in {}; delete the file it names and start Fronde again",
                directory.display()
            )
        })?;
    }
    Ok(config)
}

/// The port to listen on: the one saved by the last launch when `free` says it still is, so that
/// the pages keep their address and what the browser stored for it, else any free one (0).
pub fn port(saved: Option<&str>, free: impl Fn(u16) -> bool) -> u16 {
    saved
        .and_then(|text| text.trim().parse().ok())
        .filter(|&port| port != 0 && free(port))
        .unwrap_or(0)
}

/// Changes the node's configuration, in memory only, for the application's window.
pub fn adapt(
    config: &mut Config,
    port: u16,
    python: Option<PathBuf>,
    appimage: Option<PathBuf>,
) -> anyhow::Result<()> {
    // Loopback only: another machine reaches this node through a central it links to.
    config.server.listen = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
    let web = config.web.as_mut();
    ensure!(
        web.is_some(),
        "the application shows the chat: add [web] to its configuration"
    );
    // The window loads the node over plain http.
    if let Some(web) = web {
        web.secure_cookie = false;
    }
    // Set here rather than written in the file: the path of an AppImage's files changes at each
    // launch.
    if config.python.is_none() {
        config.python = python.map(|dir| PythonConfig { dir });
    }
    // The agent runs this binary as `fronde`, which loads the libraries the AppImage carries.
    config.agent.read.extend(appimage);
    Ok(())
}

/// Replaces the files of `to` with those of `from`: the components shipped with the application,
/// at a path that stays the same between launches, so that a configuration can name them.
pub fn copy_components(from: &Path, to: &Path) -> anyhow::Result<()> {
    fronde_hub::private::create_dir_all(to)
        .with_context(|| format!("cannot create {}", to.display()))?;
    let entries = fs::read_dir(from).with_context(|| format!("cannot read {}", from.display()))?;
    for entry in entries {
        let source = entry?.path();
        let Some(name) = source.file_name() else {
            continue;
        };
        let target = to.join(name);
        let content =
            fs::read(&source).with_context(|| format!("cannot read {}", source.display()))?;
        fronde_fs::write_atomic(&target, content)
            .with_context(|| format!("cannot write {}", target.display()))?;
    }
    Ok(())
}

/// Makes `<directory>/bin/fronde` a link to `executable`, again at each launch: agents find the
/// `fronde` command beside it on their `PATH`.
#[cfg(unix)]
pub fn install_command(directory: &Path, executable: &Path) -> anyhow::Result<PathBuf> {
    let programs = directory.join("bin");
    // Agents run what it holds.
    private_directory(&programs)?;
    let link = programs.join("fronde");
    match fs::remove_file(&link) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("cannot replace {}", link.display()));
        }
    }
    std::os::unix::fs::symlink(executable, &link)
        .with_context(|| format!("cannot create {}", link.display()))?;
    Ok(link)
}

/// Where a link needs rights, agents start the executable itself.
#[cfg(not(unix))]
pub fn install_command(_directory: &Path, executable: &Path) -> anyhow::Result<PathBuf> {
    Ok(executable.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first_launch(directory: &Path) -> PathBuf {
        configuration(directory, "alix", "Europe/Paris").unwrap()
    }

    #[test]
    fn the_application_directory_is_beside_the_data() {
        assert_eq!(
            directory(Path::new("/home/a/.local/share/fronde")),
            Path::new("/home/a/.local/share/fronde-desktop")
        );
    }

    #[test]
    fn the_first_launch_creates_the_node_and_the_next_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let directory = dir.path().join("fronde-desktop");
        let path = first_launch(&directory);
        let config = fronde_hub::config::load(&path).unwrap();
        assert_eq!(config.data.user, "alix");
        assert!(
            config
                .web
                .as_ref()
                .is_some_and(|web| web.password.is_some())
        );
        assert!(directory.join("fronde_token").is_file());
        // The key of stored secrets stays out of the data directory.
        assert_eq!(
            config.master_key_file().unwrap(),
            directory.join("master.key")
        );

        let password = fs::read(directory.join("fronde_password")).unwrap();
        fs::write(&path, "kept").unwrap();
        assert_eq!(first_launch(&directory), path);
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
        assert_eq!(
            fs::read(directory.join("fronde_password")).unwrap(),
            password
        );
    }

    #[test]
    fn a_half_made_node_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("fronde_token"), "another's").unwrap();
        let error = configuration(dir.path(), "alix", "UTC").unwrap_err();
        assert!(format!("{error:#}").contains("fronde_token"), "{error:#}");
        assert!(!dir.path().join("fronde.toml").exists());
    }

    #[test]
    fn the_port_of_the_last_launch_is_kept_while_free() {
        assert_eq!(port(Some("41234\n"), |_| true), 41234);
        assert_eq!(port(Some("41234"), |_| false), 0);
        for saved in [None, Some(""), Some("0"), Some("70000"), Some("x")] {
            assert_eq!(port(saved, |_| true), 0, "{saved:?}");
        }
    }

    #[test]
    fn the_window_gets_a_loopback_node() {
        let dir = tempfile::tempdir().unwrap();
        let path = first_launch(&dir.path().join("fronde-desktop"));
        let mut config = fronde_hub::config::load(&path).unwrap();
        config.web.as_mut().unwrap().secure_cookie = true;
        config.server.listen = "0.0.0.0:8484".parse().unwrap();
        adapt(
            &mut config,
            0,
            Some("/app/python".into()),
            Some("/mount".into()),
        )
        .unwrap();
        assert_eq!(config.server.listen.to_string(), "127.0.0.1:0");
        assert!(!config.web.as_ref().unwrap().secure_cookie);
        assert_eq!(
            config.python.as_ref().unwrap().dir,
            Path::new("/app/python")
        );
        assert!(config.agent.read.contains(&PathBuf::from("/mount")));

        // A configured Python stays.
        adapt(&mut config, 1, Some("/other".into()), None).unwrap();
        assert_eq!(
            config.python.as_ref().unwrap().dir,
            Path::new("/app/python")
        );
        config.web = None;
        assert!(adapt(&mut config, 0, None, None).is_err());
    }

    #[test]
    fn components_are_copied_over_those_of_the_last_launch() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("bundle"), dir.path().join("kept"));
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("echo.wasm"), "new").unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(to.join("echo.wasm"), "old").unwrap();
        copy_components(&from, &to).unwrap();
        assert_eq!(fs::read_to_string(to.join("echo.wasm")).unwrap(), "new");
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn a_private_directory_is_its_owners_alone() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let dir = tempfile::tempdir().unwrap();
        let open = |path: &Path| {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let path = dir.path().join("application/webview");
        private_directory(&path).unwrap();
        assert_eq!(mode(&path), 0o700);
        open(&path);
        private_directory(&path).unwrap();
        assert_eq!(mode(&path), 0o700);

        // A link is refused, and what it points to is left as it was.
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        open(&elsewhere);
        for (name, target) in [
            ("linked", &elsewhere),
            ("dangling", &dir.path().join("none")),
        ] {
            let link = dir.path().join(name);
            symlink(target, &link).unwrap();
            let error = private_directory(&link).unwrap_err().to_string();
            assert!(error.contains("is a link"), "{error}");
        }
        assert_eq!(mode(&elsewhere), 0o755);

        // A directory that others can write, on the way or behind a link, is refused unless sticky.
        let shared = dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
        let error = private_directory(&shared.join("application"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("another user can change"), "{error}");
        symlink(&shared, dir.path().join("through")).unwrap();
        let error = private_directory(&dir.path().join("through/application"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("another user can change"), "{error}");
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777)).unwrap();
        private_directory(&shared.join("application")).unwrap();
        // A directory of another user is refused even when only its owner can write it. Root owns
        // the test's files when root runs it, and root's files are trusted.
        let user = rustix::process::geteuid().as_raw();
        assert!(user == 0 || trusted(&shared, user + 1, 0).is_err());
        assert!(trusted(Path::new("relative"), user, 0).is_err());

        // The command's directory is refused in the same way.
        symlink(&elsewhere, dir.path().join("bin")).unwrap();
        assert!(install_command(dir.path(), Path::new("/fronde-desktop")).is_err());
        assert!(!elsewhere.join("fronde").exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_default_storage_is_closed_and_forgets_its_cookies() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("fr.example");
        // Made before Tauri makes it, which would leave it open.
        close_default_storage(&default).unwrap();
        assert_eq!(mode(&default), 0o700);
        fs::set_permissions(&default, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(default.join("cookies"), "session").unwrap();
        close_default_storage(&default).unwrap();
        assert_eq!(mode(&default), 0o700);
        assert!(!default.join("cookies").exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_command_follows_the_executable() {
        let dir = tempfile::tempdir().unwrap();
        install_command(dir.path(), Path::new("/first/fronde-desktop")).unwrap();
        let link = install_command(dir.path(), Path::new("/second/fronde-desktop")).unwrap();
        assert_eq!(link, dir.path().join("bin/fronde"));
        assert_eq!(
            fs::read_link(&link).unwrap(),
            Path::new("/second/fronde-desktop")
        );
    }
}
