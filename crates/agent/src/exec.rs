//! A command the node runs for a thread's agent in a folder the owner approved, outside the
//! agent's own folders. It starts through the same `fronde __confine` helper as the agent, as a
//! new process with its own Landlock rules: Landlock cannot widen the agent's.
//!
//! The command gets what the agent gets (system directories, `PATH`, program installs,
//! environment, seccomp filter, ports and scope limits) with other folders: the approved one, the
//! thread's working folder and a temporary directory of its own. It does not get the thread's
//! home, `[agent] read`, the files sent to the thread, or any token.

use crate::acp::AgentSpec;
use crate::confine::{Confine, add_hub_port, path_string};
use crate::provider::Provider;
use anyhow::{Context, ensure};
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
    /// working directory.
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

/// Runs `command` for the thread of `spec`, confined as `confine` says, until it ends, its time
/// is up or `stop` is cancelled. Dropping the future kills it too.
///
/// `confine` is the agent's, with a sandbox that reads no folder of the owner's choosing: the
/// caller leaves `[agent] read` out. `spec` gives the thread's working folder, home, provider,
/// hub and `[agent] env`; its tokens and its other directories are not used.
pub async fn run(
    confine: &Confine,
    spec: &AgentSpec,
    command: &Command,
    stop: CancellationToken,
) -> anyhow::Result<Output> {
    ensure!(!stop.is_cancelled(), "the turn is over");
    let confine = confine.ready().await;
    let work = canonical(&spec.cwd)?;
    let temporary = temporary_directory(&spec.home)?;
    let mut policy = confine.policy.clone();
    policy.cwd = command.folder.clone();
    let sandbox = policy
        .sandbox
        .as_mut()
        .context("a command runs only with the agent's sandbox")?;
    sandbox.bind_ephemeral_ports = spec.provider.id == Provider::AGY.id;
    add_hub_port(sandbox, &spec.hub_url)?;
    sandbox.pinned_write = vec![work, canonical(temporary.path())?];
    if command.write {
        sandbox.pinned_write.push(command.folder.clone());
    } else {
        sandbox.pinned_read = vec![command.folder.clone()];
    }
    let mut env = spec.env.clone();
    env.extend([
        ("HOME".to_owned(), path_string(&spec.home)?),
        ("TMPDIR".to_owned(), path_string(temporary.path())?),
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
/// the agent's temporary files.
fn temporary_directory(home: &Path) -> anyhow::Result<tempfile::TempDir> {
    let parent = home.join("tmp");
    fronde_fs::create_dir_all(&parent)
        .with_context(|| format!("cannot create {}", parent.display()))?;
    // The agent writes its home: `tmp` may be a link it made to somewhere else.
    ensure!(
        canonical(&parent)?.starts_with(canonical(home)?),
        "{} leaves the thread's home; replace it with a directory",
        parent.display()
    );
    tempfile::Builder::new()
        .prefix("exec-")
        .tempdir_in(&parent)
        .with_context(|| format!("cannot create a directory in {}", parent.display()))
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
