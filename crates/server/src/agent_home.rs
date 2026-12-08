//! Files Fronde installs before it starts a thread's agent.

use anyhow::{Context, ensure};
use fronde_agent::acp::AgentSpec;
use fronde_agent::assistant::Connector;
use fronde_hub::memory::Core;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn connector(
    start: Connector,
    data: PathBuf,
    executable: &Path,
    path: Option<OsString>,
) -> anyhow::Result<Connector> {
    let directory = executable
        .parent()
        .context("the fronde executable has no directory")?;
    let path = prepend_path("PATH", directory, path.as_deref())?;
    Ok(Arc::new(move |spec, resume, events| {
        let (start, data, mut spec, path) =
            (start.clone(), data.clone(), spec.clone(), path.clone());
        Box::pin(async move {
            prepare(&mut spec, &data, path).with_context(|| {
                format!("cannot prepare the agent's home {}", spec.home.display())
            })?;
            start(&spec, resume, events).await
        })
    }))
}

fn prepare(spec: &mut AgentSpec, data: &Path, path: String) -> anyhow::Result<()> {
    prepare_provider_files(spec, data)?;
    let python = spec.home.join(".fronde");
    private_directory(&python)?;
    fronde_fs::write_atomic(python.join("fronde.py"), crate::PYTHON_MODULE)?;
    let hub = spec
        .hub_url
        .strip_suffix("/mcp")
        .context("the hub URL must end in /mcp")?;
    let python_path = spec
        .env
        .iter()
        .find(|(name, _)| name == "PYTHONPATH")
        .map(|(_, value)| OsStr::new(value));
    let python_path = prepend_path("PYTHONPATH", &python, python_path)?;
    spec.env
        .retain(|(name, _)| !matches!(name.as_str(), "FRONDE_URL" | "PATH" | "PYTHONPATH"));
    spec.env.extend([
        ("FRONDE_URL".to_owned(), hub.to_owned()),
        ("PATH".to_owned(), path),
        ("PYTHONPATH".to_owned(), python_path),
    ]);
    Ok(())
}

fn prepend_path(name: &str, directory: &Path, previous: Option<&OsStr>) -> anyhow::Result<String> {
    let previous = previous.into_iter().flat_map(std::env::split_paths);
    std::env::join_paths(std::iter::once(directory.to_path_buf()).chain(previous))
        .with_context(|| format!("cannot set the agent's {name}"))?
        .into_string()
        .map_err(|_| anyhow::anyhow!("the agent's {name} must be valid UTF-8"))
}

fn prepare_provider_files(spec: &AgentSpec, data: &Path) -> anyhow::Result<()> {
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
