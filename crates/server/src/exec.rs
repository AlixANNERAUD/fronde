//! The bridge between the hub's `exec_in_folder` and `fronde-agent`, which confines the command
//! as it confines the agent.

use anyhow::Context as _;
use async_trait::async_trait;
use fronde_agent::confine::{Confine, Refused};
use fronde_agent::threads::{ThreadId, Threads};
use fronde_hub::config::Config;
use fronde_hub::exec::{Command, End, Output, Runner};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct FolderRunner {
    /// The agent's confinement, its sandbox without `[agent] read`: a command reads its folder.
    confine: Confine,
    threads: Arc<Threads>,
    refused: Refused,
}

/// What runs `exec_in_folder`'s commands, with `confine`, the agent's confinement through
/// `helper`. `None` when the agent runs unconfined (`[agent] sandbox = false`, or not Linux):
/// there is then no folder it cannot reach, and nothing to confine a command with. `home` is the
/// owner's.
pub fn folder_runner(
    config: &Config,
    helper: &Path,
    confine: &Confine,
    threads: Arc<Threads>,
    home: Option<&Path>,
) -> anyhow::Result<Option<Arc<dyn Runner>>> {
    if confine.policy.sandbox.is_none() {
        return Ok(None);
    }
    let sandbox = crate::agent_grants(config, helper, &[])?.0;
    let refused = Refused::new(
        &crate::protected_paths(config),
        home,
        &sandbox.read,
        |name| std::env::var_os(name),
    );
    let mut confine = confine.clone();
    confine.policy.sandbox = Some(sandbox);
    Ok(Some(Arc::new(FolderRunner {
        confine,
        threads,
        refused,
    })))
}

#[async_trait]
impl Runner for FolderRunner {
    fn folder(&self, folder: &Path, write: bool) -> Result<PathBuf, String> {
        // Before the card: the owner approves nothing that cannot run.
        fronde_agent::exec::supported().map_err(|error| error.to_string())?;
        self.refused.folder(folder, write)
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
        let spec = self
            .threads
            .spec_of(thread)
            .await?
            .context("the thread's provider is not configured")?;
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
