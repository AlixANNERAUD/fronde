//! The bridge between the hub's `exec_in_folder` and `fronde-agent`, which confines the command
//! as it confines the agent.

use anyhow::Context as _;
use async_trait::async_trait;
use fronde_agent::acp::AgentSpec;
use fronde_agent::confine::{Confine, Refused, canonical_paths, owner_homes};
use fronde_agent::threads::{ThreadId, Threads};
use fronde_hub::config::Config;
use fronde_hub::exec::{Command, End, Folder, Output, Runner};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct FolderRunner {
    /// The agent's confinement, its sandbox without `[agent] read`: a command reads its folder.
    confine: Confine,
    threads: Arc<Threads>,
    refused: Refused,
    /// The data directory, canonical: it holds the threads' working folders.
    data: PathBuf,
}

/// What runs `exec_in_folder`'s commands, with `confine`, the agent's confinement through
/// `helper`. `None` when the agent runs unconfined (`[agent] sandbox = false`, or not Linux):
/// there is then no folder it cannot reach, and nothing to confine a command with.
pub fn folder_runner(
    config: &Config,
    helper: &Path,
    confine: &Confine,
    threads: Arc<Threads>,
) -> anyhow::Result<Option<Arc<dyn Runner>>> {
    // Not looked up without a sandbox, as off Linux: nothing would use the homes, and the lookup
    // warns when it finds none.
    if confine.policy.sandbox.is_none() {
        return Ok(None);
    }
    folder_runner_for(config, helper, confine, threads, &owner_homes())
}

/// [`folder_runner`] for the owner whose homes are `homes`, so that a test uses its own.
pub fn folder_runner_for(
    config: &Config,
    helper: &Path,
    confine: &Confine,
    threads: Arc<Threads>,
    homes: &[PathBuf],
) -> anyhow::Result<Option<Arc<dyn Runner>>> {
    if confine.policy.sandbox.is_none() {
        return Ok(None);
    }
    let sandbox = crate::agent_grants(config, helper, &[])?.0;
    let refused = Refused::new(
        &crate::protected_paths(config),
        homes,
        &sandbox.read,
        // The command gets both.
        |name| {
            std::env::var_os(name)
                .into_iter()
                .chain(config.agent.env.get(name).map(OsString::from))
                .collect()
        },
    );
    let mut confine = confine.clone();
    confine.policy.sandbox = Some(sandbox);
    let data = canonical_paths(std::slice::from_ref(&config.data.dir)).remove(0);
    Ok(Some(Arc::new(FolderRunner {
        confine,
        threads,
        refused,
        data,
    })))
}

impl FolderRunner {
    async fn spec(&self, thread: ThreadId) -> anyhow::Result<AgentSpec> {
        self.threads
            .spec_of(thread)
            .await?
            .context("the thread's provider is not configured")
    }
}

#[async_trait]
impl Runner for FolderRunner {
    async fn folder(&self, thread: ThreadId, folder: &Path, write: bool) -> Result<Folder, String> {
        // Before the card: the owner approves nothing that cannot run.
        fronde_agent::exec::supported().map_err(|error| error.to_string())?;
        let spec = self
            .spec(thread)
            .await
            .map_err(|error| format!("{error:#}"))?;
        let (path, thread_folder) =
            self.refused
                .folder_then(folder, write, Some(&self.data), |folder| {
                    fronde_agent::exec::thread_folder_access(&spec, folder, write)
                        .map_err(|error| format!("{error:#}"))
                })?;
        fronde_agent::exec::check_grants(&self.confine, &spec, &path, write)
            .map_err(|error| format!("{error:#}"))?;
        Ok(Folder {
            path,
            thread_folder,
        })
    }

    async fn thread_title(&self, thread: ThreadId) -> Option<String> {
        match self.threads.get(thread).await {
            Ok(row) => row.map(|row| row.title),
            Err(error) => {
                tracing::error!("cannot read thread {thread}: {error:#}");
                None
            }
        }
    }

    async fn owner_turn(&self, thread: ThreadId, turn: Option<u64>) -> Option<CancellationToken> {
        self.threads.owner_turn(thread, turn).await
    }

    async fn run(
        &self,
        thread: ThreadId,
        command: &Command,
        stop: CancellationToken,
    ) -> anyhow::Result<Output> {
        let spec = self.spec(thread).await?;
        let command = fronde_agent::exec::Command {
            program: command.program.clone(),
            args: command.args.clone(),
            folder: command.folder.clone(),
            write: command.write,
            timeout: command.timeout,
        };
        let output = fronde_agent::exec::run(&self.confine, &spec, &command, stop).await?;
        Ok(Output {
            stdout: output.stdout,
            stderr: output.stderr,
            end: match output.end {
                fronde_agent::exec::End::Exit(code) => End::Exit(code),
                fronde_agent::exec::End::Signal(signal) => End::Signal(signal),
                fronde_agent::exec::End::TimedOut => End::TimedOut,
                fronde_agent::exec::End::Stopped => End::Stopped,
            },
        })
    }
}
