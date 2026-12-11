//! Local owner commands. Holding the node lock rules out another task or a running agent
//! during checkout. These commands do not connect to a provider, a remote or the hub.

use super::{PROJECTS, Project, TASKS, Task, git, repository};
use anyhow::{Context as _, ensure};
use clap::Subcommand;
use fronde_agent::confine::owner_homes;
use fronde_agent::threads::{ThreadId, Threads, thread_dirs};
use fronde_db::{DatabaseConnection, kv};
use fronde_hub::config::{Config, WebMode};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub(crate) enum Action {
    /// Register the root of an existing local checkout.
    Add {
        name: String,
        path: PathBuf,
        /// Optional owner/repository label. Never a URL or token.
        #[arg(long)]
        github: Option<String>,
    },
    /// Show registered projects.
    List,
    /// Start a fresh conversation with a linked worktree, without sending a message.
    Task {
        name: String,
        title: String,
        /// HEAD, a local branch, refs/remotes/<remote>/<branch> or a full commit ID.
        #[arg(long, default_value = "HEAD")]
        base: String,
    },
    /// Show task numbers, branches, base commits and checkout paths.
    Tasks,
    /// Forget the binding after you remove the linked worktree yourself.
    Detach { thread: i64 },
    /// Forget a project that has no tasks. No files or branches are removed.
    Remove { name: String },
}

fn name_ok(name: &str, max: usize) -> bool {
    (1..=max).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn github_ok(label: &str) -> bool {
    let Some((owner, repo)) = label.split_once('/') else {
        return false;
    };
    name_ok(owner, 39)
        && !owner.contains(['.', '_'])
        && !owner.starts_with('-')
        && !owner.ends_with('-')
        && !owner.contains("--")
        && name_ok(repo, 100)
}

fn approved(config: &Config, path: &Path) -> anyhow::Result<PathBuf> {
    ensure!(
        cfg!(target_os = "linux") && config.agent.sandbox,
        "enable the agent sandbox on Linux"
    );
    let sandbox = crate::agent_grants(config, &std::env::current_exe()?, &config.agent.read)?.0;
    let refused = crate::exec::refused_folders(config, &owner_homes(), &sandbox.read);
    let root = refused.folder(path, true).map_err(anyhow::Error::msg)?;
    ensure!(
        !root
            .to_string_lossy()
            .chars()
            .any(fronde_protocol::text::hidden),
        "use a project path without hidden characters"
    );
    Ok(root)
}

async fn all<T: DeserializeOwned>(db: &DatabaseConnection, scope: &str) -> anyhow::Result<Vec<T>> {
    kv::values(db, scope)
        .await?
        .iter()
        .map(|value| Ok(serde_json::from_slice(value)?))
        .collect()
}

async fn add(
    config: &Config,
    db: &DatabaseConnection,
    name: &str,
    path: &Path,
    github: Option<&str>,
) -> anyhow::Result<()> {
    ensure!(
        name_ok(name, 64) && !name.starts_with('-'),
        "use a project name of 1 to 64 letters, digits, dots, underscores or dashes"
    );
    ensure!(
        github.is_none_or(github_ok),
        "give --github as owner/repository, without a URL or credentials"
    );
    let root = approved(config, path)?;
    let inside = git::command(&root)?
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()?;
    ensure!(
        inside.status.success() && inside.stdout == b"true\n",
        "use the root of a non-bare Git checkout"
    );
    let (git_dev, git_ino) = git::identity(&root.join(".git"))?;
    for previous in all::<Project>(db, PROJECTS).await? {
        ensure!(
            previous.name != name
                && previous.root != root
                && (previous.git_dev, previous.git_ino) != (git_dev, git_ino),
            "project name or checkout already registered; see project list"
        );
    }
    let project = Project {
        name: name.into(),
        root,
        github: github.map(str::to_owned),
        git_dev,
        git_ino,
    };
    kv::set(db, PROJECTS, name, serde_json::to_vec(&project)?, None).await?;
    println!("Registered {name} at {}", project.root.display());
    Ok(())
}

async fn create(
    config: &Config,
    db: &DatabaseConnection,
    data: &Path,
    name: &str,
    title: &str,
    base: &str,
) -> anyhow::Result<()> {
    config.check_web()?;
    ensure!(
        config
            .web
            .as_ref()
            .is_some_and(|web| web.mode == WebMode::Developer && web.password.is_some()),
        "enable the password-protected developer chat in [web]"
    );
    let project = Project::load(db, name).await?;
    project.check()?;
    approved(config, &project.root)?;
    let commit = git::base_commit(&project.root, base)?;
    let provider = crate::configured_providers(config)
        .first()
        .context("configure a provider account")?
        .0
        .id;
    crate::agent_home::private_directory(&data.join("threads"))?;
    let (transaction, thread) = Threads::prepare_owner_thread(db, data, provider, title).await?;
    let work = thread_dirs(data, thread).work;
    crate::agent_home::private_directory(&work)?;
    let checkout = work.join("checkout");
    let branch = format!(
        "fronde/{thread}-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    // Never attempt compensating deletion: Git and SQLite cannot commit atomically. An
    // interrupted setup leaves any files/branch for the owner to inspect, not another agent.
    let recovery = || {
        format!(
            "inspect git worktree list, branch {branch} and {}",
            checkout.display()
        )
    };
    git::add(&project.root, &checkout, &branch, &commit).with_context(recovery)?;
    let (checkout_dev, checkout_ino) = git::identity(&checkout).with_context(recovery)?;
    let task = Task {
        thread,
        project: name.into(),
        base: base.into(),
        base_commit: commit.clone(),
        branch: branch.clone(),
        github: project.github,
        checkout_dev,
        checkout_ino,
    };
    kv::set(
        &transaction,
        TASKS,
        &thread.to_string(),
        serde_json::to_vec(&task)?,
        None,
    )
    .await
    .with_context(recovery)?;
    transaction.commit().await.with_context(recovery)?;
    println!(
        "Thread {thread} on {branch} at {commit}\n{}\nOpen /t/{thread} and ask the agent to work in checkout/.",
        checkout.display()
    );
    Ok(())
}

pub(crate) async fn run(path: &Path, action: &Action) -> anyhow::Result<()> {
    crate::hardening::harden()?;
    let config = fronde_hub::config::load(path)?;
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let data = config.data.dir.canonicalize()?;
    let _running = fronde_db::running::claim(&data, "fronde project")?;
    let db = fronde_db::open(&data).await?;
    match action {
        Action::Add { name, path, github } => {
            add(&config, &db, name, path, github.as_deref()).await?
        }
        Action::List => {
            let mut projects = all::<Project>(&db, PROJECTS).await?;
            projects.sort_by(|a, b| a.name.cmp(&b.name));
            for project in projects {
                println!(
                    "{}\t{}\t{}",
                    project.name,
                    project.root.display(),
                    project.github.as_deref().unwrap_or("-")
                );
            }
        }
        Action::Task { name, title, base } => {
            create(&config, &db, &data, name, title, base).await?
        }
        Action::Tasks => {
            let mut tasks = all::<Task>(&db, TASKS).await?;
            tasks.sort_by_key(|task| task.thread);
            for task in tasks {
                let checkout = thread_dirs(&data, task.thread).work.join("checkout");
                let state = match repository(&db, task.thread).await {
                    Ok(Some(repo))
                        if git::identity(&checkout).ok()
                            == Some((repo.checkout_dev, repo.checkout_ino)) =>
                    {
                        "present"
                    }
                    _ => "check paths",
                };
                println!(
                    "{}\t{}\t{}\t{}\t{}\t{}\t{state}",
                    task.thread,
                    task.project,
                    task.branch,
                    task.base,
                    task.base_commit,
                    checkout.display()
                );
            }
        }
        Action::Detach { thread } => {
            let thread = ThreadId(*thread);
            let repo = repository(&db, thread)
                .await?
                .context("no Git task for that thread")?;
            let checkout = thread_dirs(&data, thread).work.join("checkout");
            git::require_removed(&repo.root, &checkout, &repo.branch)?;
            kv::delete(&db, TASKS, &thread.to_string()).await?;
            println!(
                "Forgot task {thread}; kept branch {} (base {})",
                repo.branch, repo.base_commit
            );
        }
        Action::Remove { name } => {
            ensure!(
                !all::<Task>(&db, TASKS)
                    .await?
                    .iter()
                    .any(|task| task.project == *name),
                "project has bound tasks; see project tasks"
            );
            ensure!(
                kv::delete(&db, PROJECTS, name).await?,
                "unknown project; see project list"
            );
            println!("Forgot project {name}; no files removed");
        }
    }
    Ok(())
}
