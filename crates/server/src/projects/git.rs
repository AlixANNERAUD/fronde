//! Git runs only in the primary checkout registered by the owner. Never discover a repository
//! from an agent's folder or follow the `.git` file the agent can replace.

use anyhow::{Context as _, bail, ensure};
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

#[cfg(target_os = "linux")]
pub(super) fn identity(dir: &Path) -> anyhow::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    let metadata = dir.symlink_metadata()?;
    ensure!(
        metadata.is_dir() && metadata.uid() == rustix::process::getuid().as_raw(),
        "use a directory you own, not a link"
    );
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn identity(_: &Path) -> anyhow::Result<(u64, u64)> {
    bail!("Git projects require Linux with the agent sandbox")
}

fn absent(path: &Path) -> std::io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

fn isolated() -> Command {
    let mut command = Command::new("git");
    // Run the config check outside the repository. No inherited GIT_DIR, external diff, pager,
    // credential helper, secret, environment configuration or relative PATH entry.
    command
        .env_clear()
        .current_dir("/")
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .args(["--no-pager", "--no-replace-objects", "--no-optional-locks"])
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "submodule.recurse=false",
        ])
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"]);
    command
}

// Not a denylist: new Git settings may also name a program. No include[If], hook, filter,
// fsmonitor, worktree configuration or diff driver. Never print keys or read remote URLs.
fn ordinary(key: &str) -> bool {
    match key {
        "core.repositoryformatversion"
        | "core.filemode"
        | "core.bare"
        | "core.logallrefupdates"
        | "core.ignorecase"
        | "core.precomposeunicode"
        | "core.symlinks"
        | "core.autocrlf"
        | "extensions.objectformat"
        | "user.name"
        | "user.email" => true,
        _ if key.starts_with("remote.") => {
            matches!(key.rsplit('.').next(), Some("url" | "fetch" | "pushurl"))
        }
        _ if key.starts_with("branch.") => {
            matches!(key.rsplit('.').next(), Some("remote" | "merge" | "rebase"))
        }
        _ => false,
    }
}

/// A local Git invocation. Callers supply a fixed command with validated arguments, never
/// a shell command. This is for the registered *source*, not arbitrary working folders.
pub(crate) fn command(repo: &Path) -> anyhow::Result<Command> {
    ensure!(
        repo.is_absolute() && repo.canonicalize()? == repo,
        "restore the original checkout path"
    );
    identity(repo)?;
    let dir = repo.join(".git");
    identity(&dir).context("use a primary Git checkout with its own .git directory")?;
    for subdir in [
        "objects",
        "objects/info",
        "refs",
        "refs/heads",
        "refs/heads/fronde",
        "logs",
        "logs/refs",
        "logs/refs/heads",
        "logs/refs/heads/fronde",
        "worktrees",
    ] {
        let path = dir.join(subdir);
        if !absent(&path)? {
            identity(&path)
                .context("use an ordinary checkout without redirected Git directories")?;
        }
    }
    for file in ["commondir", "config.worktree", "objects/info/alternates"] {
        ensure!(
            absent(&dir.join(file))?,
            "use a full checkout without shared objects or worktree configuration"
        );
    }
    let config = dir.join("config");
    let metadata = config.symlink_metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= 1024 * 1024,
        "use a regular Git config file of at most 1 MiB"
    );
    let keys = isolated()
        .args([
            "config",
            "--no-includes",
            "--null",
            "--name-only",
            "--list",
            "--file",
        ])
        .arg(&config)
        .output()
        .context("install Git on the node")?;
    ensure!(keys.status.success(), "check the repository's .git/config");
    let keys = std::str::from_utf8(&keys.stdout).context("use UTF-8 Git setting names")?;
    ensure!(
        keys.split_terminator('\0').all(ordinary),
        "unsupported repository settings: use an ordinary clone without local includes, hooks or filters"
    );
    let mut git = isolated();
    git.current_dir(repo).env(
        "GIT_CEILING_DIRECTORIES",
        repo.parent().context("use a checkout below /")?,
    );
    Ok(git)
}

pub(super) fn base_commit(repo: &Path, base: &str) -> anyhow::Result<String> {
    let is_id = |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit());
    let revision = if base == "HEAD" || is_id(base) {
        base.to_owned()
    } else {
        ensure!(
            base.len() <= 255
                && !base.starts_with('-')
                && !base.contains("..")
                && base.split('/').all(|part| !part.is_empty()
                    && !part.starts_with('.')
                    && !part.ends_with('.')
                    && !part.ends_with(".lock")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))),
            "use HEAD, a branch name, a remote-tracking ref or a full commit ID as --base"
        );
        if base.starts_with("refs/remotes/") || base.starts_with("refs/heads/") {
            base.to_owned()
        } else {
            format!("refs/heads/{base}")
        }
    };
    let output = command(repo)?
        .args(["rev-parse", "--verify", "--end-of-options"])
        .arg(format!("{revision}^{{commit}}"))
        .output()?;
    let id = std::str::from_utf8(&output.stdout)?.trim();
    ensure!(
        output.status.success() && is_id(id) && (!is_id(base) || base.eq_ignore_ascii_case(id)),
        "no such local commit: check --base or fetch it yourself first"
    );
    Ok(id.into())
}

pub(super) fn add(repo: &Path, checkout: &Path, branch: &str, commit: &str) -> anyhow::Result<()> {
    ensure!(absent(checkout)?, "the task path is already occupied");
    let status = command(repo)?
        .args(["worktree", "add", "--no-track", "-b", branch])
        .arg(checkout)
        .arg(commit)
        .stdout(Stdio::null())
        .status()?;
    ensure!(
        status.success(),
        "Git could not add the worktree; check disk space, permissions and git worktree list"
    );
    Ok(())
}

pub(super) fn require_removed(repo: &Path, checkout: &Path, branch: &str) -> anyhow::Result<()> {
    ensure!(
        absent(checkout)?,
        "the checkout still exists; save your work before removing it yourself"
    );
    let list = command(repo)?
        .args(["worktree", "list", "--porcelain", "-z"])
        .output()?;
    ensure!(
        list.status.success(),
        "check git worktree list in the registered repository"
    );
    let path = format!("worktree {}", checkout.display());
    let head = format!("branch refs/heads/{branch}");
    if list
        .stdout
        .split(|b| *b == 0)
        .any(|line| line == path.as_bytes() || line == head.as_bytes())
    {
        bail!("Git still lists the task worktree or branch; inspect git worktree list");
    }
    Ok(())
}
