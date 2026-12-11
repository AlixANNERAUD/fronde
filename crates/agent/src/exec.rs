//! A command the node runs for a thread's agent in a folder the owner approved, outside the
//! agent's own folders. It starts through the same `fronde __confine` helper as the agent, as a
//! new process with its own Landlock rules: Landlock cannot widen the agent's.
//!
//! The command gets what the agent gets (system directories, `PATH`, program installs,
//! environment, seccomp filter, ports and scope limits) with other folders: the approved one, the
//! thread's working folder and a temporary directory of its own, which is its `HOME` and its
//! `TMPDIR`. It does not get the thread's home, `[agent] read`, the files sent to the thread, any
//! token or the hub's port.

use crate::acp::AgentSpec;
use crate::confine::{Confine, Support, path_string, url_port};
use crate::provider::Provider;
use anyhow::{Context, bail, ensure};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// The bytes kept from the start of each output stream.
pub const OUTPUT_HEAD: usize = 8 * 1024;
/// The bytes kept from the end of each output stream: where a build or a test says what failed.
pub const OUTPUT_TAIL: usize = 24 * 1024;
/// How long output is still read once the command's processes are killed. Only a process that
/// left the process group can hold a pipe open longer.
const DRAIN: Duration = Duration::from_secs(2);

/// What to run, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    /// The approved folder, canonical ([`crate::confine::Refused::folder`]): the command's
    /// working directory. [`run`] refuses a path that is not canonical any more.
    pub folder: PathBuf,
    /// Whether the command may write in `folder`.
    pub write: bool,
    pub timeout: Duration,
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    Signal(i32),
    TimedOut,
    /// Its turn ended or was stopped.
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub end: End,
}

/// Why this kernel cannot confine a command, if it cannot. The agent starts from an older
/// Landlock than a command needs: a program the owner approved must not signal Fronde, which the
/// agent itself can below ABI 6.
pub fn supported() -> anyhow::Result<()> {
    require(Support::probe())
}

fn require(support: Support) -> anyhow::Result<()> {
    let found = match support.abi {
        0 => "no Landlock".to_owned(),
        abi => format!("Landlock ABI {abi}"),
    };
    ensure!(
        support.scopes(),
        "the kernel is too old to run a command in another folder: it needs Landlock ABI 6 \
         (Linux 6.12) or later, and this one has {found}. Do not retry; ask the owner to upgrade \
         the kernel"
    );
    Ok(())
}

/// The access of a command to the thread's working folder when `folder` holds it: `Some` with
/// whether the command writes that folder, which it does as the thread's agent may, whatever
/// `write` says of `folder`. An error when the command cannot have both: `folder` is inside the
/// working folder, which the agent reaches already, or the command would write a folder that
/// holds a read-only one.
pub fn thread_folder_access(
    spec: &AgentSpec,
    folder: &Path,
    write: bool,
) -> anyhow::Result<Option<bool>> {
    let work = canonical(&spec.cwd)?;
    let folder = canonical(folder)?;
    ensure!(
        !folder.starts_with(&work),
        "{} is your working folder or inside it, which you reach already: run the program \
         yourself, without this tool",
        folder.display()
    );
    if !work.starts_with(&folder) {
        return Ok(None);
    }
    ensure!(
        !(write && spec.read_only_workspace),
        "{} holds your working folder, which you may only read, so no command may write it; \
         leave out --write, or give a folder that does not hold your working folder",
        folder.display()
    );
    Ok(Some(!spec.read_only_workspace))
}

/// Refuses a command in `folder`, canonical, whose grants [`run`] would refuse. The node calls it
/// before the card: nothing that the owner approves may fail to run.
pub fn check_grants(
    confine: &Confine,
    spec: &AgentSpec,
    folder: &Path,
    write: bool,
) -> anyhow::Result<()> {
    let sandbox = confine
        .policy
        .sandbox
        .as_ref()
        .context("a command runs only with the agent's sandbox")?;
    // Its temporary directory is not made yet: any name in `tmp` overlaps what it will.
    let temporary = canonical(&spec.home)?.join("tmp").join("exec-");
    let work = canonical(&spec.cwd)?;
    command_folders(
        &sandbox.write,
        work,
        !spec.read_only_workspace,
        folder,
        write,
        temporary,
    )?;
    Ok(())
}

/// The folders granted to a command besides its sandbox's, to read only and to write too: the
/// thread's, the approved one and the temporary one. An error when one that it may only read
/// overlaps one that it may write, `sandbox_write` included: Landlock rules add up, so that it
/// would be writable. The one exception is the thread's folder inside the approved one, which
/// the card says.
fn command_folders(
    sandbox_write: &[PathBuf],
    work: PathBuf,
    work_writes: bool,
    folder: &Path,
    write: bool,
    temporary: PathBuf,
) -> anyhow::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut read = Vec::new();
    let mut written = vec![temporary];
    for (path, writes) in [(work.clone(), work_writes), (folder.to_path_buf(), write)] {
        if writes {
            written.push(path);
        } else {
            read.push(path);
        }
    }
    for only_read in &read {
        let overlap = sandbox_write.iter().chain(&written).find(|written| {
            (written.starts_with(only_read) || only_read.starts_with(written))
                && !(only_read == folder && **written == work && work.starts_with(folder))
        });
        if let Some(written) = overlap {
            bail!(
                "the command may write {}, which overlaps {}, which it may only read: give \
                 another folder",
                written.display(),
                only_read.display()
            );
        }
    }
    Ok((read, written))
}

/// Runs `command` for the thread of `spec`, confined as `confine` says, until it ends, its time
/// is up or `stop` is cancelled. Dropping the future kills it too.
///
/// `confine` is the agent's, with a sandbox that reads no folder of the owner's choosing: the
/// caller leaves `[agent] read` out. `spec` gives the thread's working folder, home, provider,
/// hub and `[agent] env`; its tokens and its other directories are not used. The command cannot
/// connect to the hub's port, and writes the working folder only when the agent of `spec` may.
/// An error, with nothing run, on a kernel older than [`supported`] asks, or when
/// [`thread_folder_access`] refuses the folder.
pub async fn run(
    confine: &Confine,
    spec: &AgentSpec,
    command: &Command,
    stop: CancellationToken,
) -> anyhow::Result<Output> {
    ensure!(!stop.is_cancelled(), "the turn is over");
    supported()?;
    // The grants below are compared as paths, and the helper opens them without following a link.
    ensure!(
        command
            .folder
            .canonicalize()
            .is_ok_and(|now| now == command.folder),
        "{} changed after the node checked it; give the folder's full path again",
        command.folder.display()
    );
    thread_folder_access(spec, &command.folder, command.write)?;
    let confine = confine.ready().await;
    let work = canonical(&spec.cwd)?;
    let temporary = Temporary::create(&spec.home)?;
    let mut policy = confine.policy.clone();
    policy.cwd = command.folder.clone();
    let sandbox = policy
        .sandbox
        .as_mut()
        .context("a command runs only with the agent's sandbox")?;
    sandbox.bind_ephemeral_ports = spec.provider.id == Provider::AGY.id;
    // The command has no token and nothing to do with the hub, even on a port it shares.
    let hub = url_port(&spec.hub_url);
    sandbox.connect_ports.retain(|&port| Some(port) != hub);
    (sandbox.pinned_read, sandbox.pinned_write) = command_folders(
        &sandbox.write,
        work,
        !spec.read_only_workspace,
        &command.folder,
        command.write,
        temporary.path.clone(),
    )?;
    // A `HOME` it can write, so that tools keep their caches somewhere.
    let temporary_path = path_string(&temporary.path)?;
    let mut env = spec.env.clone();
    env.extend([
        ("HOME".to_owned(), temporary_path.clone()),
        ("TMPDIR".to_owned(), temporary_path),
    ]);
    let unit = confine
        .scope
        .as_ref()
        .map(|scope| scope.new_unit_named(&format!("t{}-exec", spec.thread)));
    let helper = confine.helper_command(policy, env, &command.program, &command.args, unit)?;

    let mut process = tokio::process::Command::new(&helper.program);
    process
        .args(&helper.args)
        .envs(helper.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // A group of its own, so that what it starts is killed with it.
    #[cfg(target_os = "linux")]
    process.process_group(0);
    let mut child = process.spawn().context("cannot start the command")?;
    let scope = helper
        .unit
        .zip(confine.scope.as_ref())
        .map(|(unit, scope)| scope.stop_on_drop(unit));
    let group = ProcessGroup::of(&child);
    let stdout = Stream::collect(child.stdout.take());
    let stderr = Stream::collect(child.stderr.take());
    let end = tokio::select! {
        status = child.wait() => ended(status.context("cannot wait for the command")?),
        () = tokio::time::sleep(command.timeout) => End::TimedOut,
        () = stop.cancelled() => End::Stopped,
    };
    // Whatever it left running goes too.
    drop(group);
    drop(scope);
    if matches!(end, End::TimedOut | End::Stopped) {
        child.kill().await.context("cannot stop the command")?;
    }
    let (stdout, stderr) = tokio::join!(stdout.finish(), stderr.finish());
    Ok(Output {
        stdout,
        stderr,
        end,
    })
}

fn canonical(path: &Path) -> anyhow::Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("cannot find the directory {}", path.display()))
}

/// A temporary directory for one command, in the thread's `tmp`: the command reads nothing of
/// the agent's temporary files. The agent writes its home and could put a link on the way, so
/// each step goes through a directory descriptor and follows none: neither the directory nor its
/// removal can be moved elsewhere. Removed when dropped.
struct Temporary {
    /// The thread's `tmp`.
    #[cfg(target_os = "linux")]
    parent: std::os::fd::OwnedFd,
    #[cfg(target_os = "linux")]
    name: String,
    /// Where the helper finds it, which it opens without following a link.
    path: PathBuf,
}

#[cfg(target_os = "linux")]
impl Temporary {
    fn create(home: &Path) -> anyhow::Result<Self> {
        use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, mkdirat, openat, openat2};
        let home = canonical(home)?;
        let directory = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let at_home = openat2(
            CWD,
            &home,
            directory,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .with_context(|| format!("cannot open the home {}", home.display()))?;
        let private = Mode::from_raw_mode(0o700);
        let tmp = home.join("tmp");
        match mkdirat(&at_home, "tmp", private) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot create {}", tmp.display()));
            }
        }
        let parent = openat(&at_home, "tmp", directory | OFlags::NOFOLLOW, Mode::empty())
            .with_context(|| {
                format!(
                    "cannot open {}; the agent must keep it a directory, not a link",
                    tmp.display()
                )
            })?;
        let name = format!("exec-{}", uuid::Uuid::new_v4().simple());
        mkdirat(&parent, name.as_str(), private)
            .with_context(|| format!("cannot create a directory in {}", tmp.display()))?;
        let path = tmp.join(&name);
        Ok(Self { parent, name, path })
    }
}

#[cfg(target_os = "linux")]
impl Drop for Temporary {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd as _;
        // Through the descriptor: a `tmp` replaced meanwhile leads nowhere else.
        let path = format!("/proc/self/fd/{}/{}", self.parent.as_raw_fd(), self.name);
        if let Err(error) = std::fs::remove_dir_all(path) {
            tracing::warn!("cannot remove {}: {error}", self.path.display());
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl Temporary {
    fn create(_: &Path) -> anyhow::Result<Self> {
        anyhow::bail!("a command runs only with the agent's sandbox, on Linux")
    }
}

#[cfg(unix)]
fn ended(status: std::process::ExitStatus) -> End {
    use std::os::unix::process::ExitStatusExt as _;
    match status.code() {
        Some(code) => End::Exit(code),
        None => End::Signal(status.signal().unwrap_or_default()),
    }
}

#[cfg(not(unix))]
fn ended(status: std::process::ExitStatus) -> End {
    End::Exit(status.code().unwrap_or(1))
}

/// The command's process group, killed when dropped.
struct ProcessGroup {
    #[cfg(target_os = "linux")]
    leader: Option<rustix::process::Pid>,
}

impl ProcessGroup {
    fn of(child: &tokio::process::Child) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = child;
        Self {
            #[cfg(target_os = "linux")]
            leader: child
                .id()
                .and_then(|id| i32::try_from(id).ok())
                .and_then(rustix::process::Pid::from_raw),
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(leader) = self.leader {
            // An error says that nothing is left in the group.
            let _ = rustix::process::kill_process_group(leader, rustix::process::Signal::KILL);
        }
    }
}

/// One output stream, read as it comes so that the command never blocks on it.
struct Stream {
    kept: Arc<Mutex<Capped>>,
    reader: JoinHandle<()>,
}

impl Stream {
    fn collect(pipe: Option<impl AsyncRead + Unpin + Send + 'static>) -> Self {
        let kept = Arc::new(Mutex::new(Capped::default()));
        let into = kept.clone();
        let reader = tokio::spawn(async move {
            let Some(mut pipe) = pipe else { return };
            let mut buffer = [0; 8192];
            while let Ok(read) = pipe.read(&mut buffer).await
                && read > 0
            {
                into.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(&buffer[..read]);
            }
        });
        Self { kept, reader }
    }

    async fn finish(mut self) -> String {
        if tokio::time::timeout(DRAIN, &mut self.reader).await.is_err() {
            self.reader.abort();
        }
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .text()
    }
}

#[derive(Default)]
struct Capped {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    cut: usize,
}

impl Capped {
    fn push(&mut self, bytes: &[u8]) {
        let (head, rest) = bytes.split_at(bytes.len().min(OUTPUT_HEAD - self.head.len()));
        self.head.extend_from_slice(head);
        self.tail.extend(rest);
        let excess = self.tail.len().saturating_sub(OUTPUT_TAIL);
        self.tail.drain(..excess);
        self.cut += excess;
    }

    /// The stream as text, with a note where bytes were cut.
    fn text(&self) -> String {
        let (first, second) = self.tail.as_slices();
        let tail = [first, second].concat();
        if self.cut == 0 {
            return String::from_utf8_lossy(&[&self.head[..], &tail].concat()).into_owned();
        }
        format!(
            "{}\n[{} bytes cut here]\n{}",
            String::from_utf8_lossy(&self.head),
            self.cut,
            String::from_utf8_lossy(&tail)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent writes its home: a link in place of `tmp` moves neither a command's temporary
    /// directory nor its removal.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_temporary_directory_follows_no_link() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let tmp = home.path().join("tmp");
        std::os::unix::fs::symlink(outside.path(), &tmp).unwrap();
        let error = Temporary::create(home.path()).err().unwrap();
        assert!(format!("{error:#}").contains("not a link"), "{error:#}");
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);

        std::fs::remove_file(&tmp).unwrap();
        let temporary = Temporary::create(home.path()).unwrap();
        assert!(
            temporary
                .path
                .starts_with(home.path().canonicalize().unwrap())
        );
        std::fs::write(temporary.path.join("made"), "").unwrap();
        // `tmp` is swapped for a link while the command runs.
        let moved = home.path().join("moved");
        std::fs::rename(&tmp, &moved).unwrap();
        std::os::unix::fs::symlink(outside.path(), &tmp).unwrap();
        let name = temporary.name.clone();
        std::fs::create_dir(outside.path().join(&name)).unwrap();
        std::fs::write(outside.path().join(&name).join("kept"), "").unwrap();
        drop(temporary);
        assert!(outside.path().join(&name).join("kept").exists());
        assert!(!moved.join(&name).exists());
    }

    #[test]
    fn a_command_needs_a_kernel_that_scopes_signals() {
        let kernel = |abi| Support { abi, seccomp: true };
        let error = require(kernel(5)).unwrap_err().to_string();
        assert!(
            error.contains("too old") && error.contains("ABI 5"),
            "{error}"
        );
        require(kernel(6)).unwrap();
        let error = require(kernel(0)).unwrap_err().to_string();
        assert!(error.contains("has no Landlock."), "{error}");
    }

    #[test]
    fn a_read_only_folder_overlaps_no_writable_one() {
        let granted = |work: &str, work_writes, folder: &str, write, devices: &[PathBuf]| {
            let temporary = PathBuf::from("/home/tmp/exec-1");
            command_folders(
                devices,
                PathBuf::from(work),
                work_writes,
                &PathBuf::from(folder),
                write,
                temporary,
            )
        };
        // The thread's folder inside the approved one keeps its access, as the card says.
        let (read, written) = granted("/a/work", true, "/a", false, &[]).unwrap();
        assert_eq!(read, [PathBuf::from("/a")]);
        assert_eq!(
            written,
            [PathBuf::from("/home/tmp/exec-1"), PathBuf::from("/a/work")]
        );
        for refused in [
            granted("/work", true, "/home", false, &[]),
            granted("/work", true, "/a", false, &[PathBuf::from("/a/device")]),
            granted("/a/work", false, "/a", true, &[]),
            granted("/work", false, "/a", false, &[PathBuf::from("/work")]),
        ] {
            let error = refused.unwrap_err().to_string();
            assert!(error.contains("which overlaps"), "{error}");
        }
    }

    #[test]
    fn output_keeps_its_start_and_its_end() {
        let mut output = Capped::default();
        output.push(b"all of ");
        output.push(b"it");
        assert_eq!(output.text(), "all of it");

        let mut output = Capped::default();
        output.push(&vec![b'a'; OUTPUT_HEAD]);
        output.push(&[b'M'; 100]);
        output.push(&vec![b'c'; OUTPUT_TAIL]);
        let text = output.text();
        assert!(text.starts_with(&"a".repeat(OUTPUT_HEAD)));
        assert!(text.ends_with(&"c".repeat(OUTPUT_TAIL)));
        assert!(text.contains("\n[100 bytes cut here]\n"), "no note");
        assert!(!text.contains('M'));
    }
}
