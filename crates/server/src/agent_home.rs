//! Files Fronde installs before it starts a thread's agent.

use anyhow::{Context, ensure};
use fronde_agent::acp::AgentSpec;
use fronde_agent::assistant::Connector;
use fronde_hub::memory::Core;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn connector(start: Connector, data: PathBuf) -> Connector {
    Arc::new(move |spec, resume, events| {
        let (start, data, spec) = (start.clone(), data.clone(), spec.clone());
        Box::pin(async move {
            prepare(&spec, &data).with_context(|| {
                format!("cannot prepare the agent's home {}", spec.home.display())
            })?;
            start(&spec, resume, events).await
        })
    })
}

fn prepare(spec: &AgentSpec, data: &Path) -> anyhow::Result<()> {
    let Some(files) = spec.provider.home_files else {
        return Ok(());
    };

    let instructions = spec.home.join(files.instructions);
    let mut text = spec.system_prompt.clone();
    text.push('\n');
    let core = Core::read(&data.join("memory"));
    for (name, content) in [("USER.md", core.user), ("MEMORY.md", core.memory)] {
        if !content.trim().is_empty() {
            writeln!(text, "\n## {name}\n{content}")?;
        }
    }
    private_directory(instructions.parent().expect("instructions are in the home"))?;
    fronde_fs::write_atomic(&instructions, text)
        .with_context(|| format!("cannot write {}", instructions.display()))?;

    let source = data.join("skills");
    let skills = spec.home.join(files.skills);
    private_directory(skills.parent().expect("skills are in the home"))?;
    replace_skills(&source, &skills)
        .with_context(|| format!("cannot copy {} to {}", source.display(), skills.display()))
}

fn private_directory(path: &Path) -> anyhow::Result<()> {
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

fn is_directory_entry(metadata: &fs::Metadata) -> bool {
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
            fronde_fs::write_atomic(&target, fs::read(entry.path())?)?;
        }
    }
    Ok(())
}
