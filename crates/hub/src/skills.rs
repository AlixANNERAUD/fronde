//! Version approved changes to the node's shared skills.

use crate::memory::git;
use anyhow::{Context, Result, ensure};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::{Mutex, MutexGuard};

static SKILLS: Mutex<()> = Mutex::new(());

/// Keep a thread's home copy consistent with a write and its Git commit.
pub fn lock() -> MutexGuard<'static, ()> {
    SKILLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) struct Change {
    root: PathBuf,
    pub(crate) relative: String,
    pub(crate) before: Option<String>,
    pub(crate) after: String,
}

impl Change {
    pub(crate) fn plan(root: PathBuf, name: &str, content: &str) -> Result<Self> {
        ensure!(
            !name.is_empty()
                && name.len() <= 64
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-')),
            "use a skill name of 1 to 64 lowercase letters, digits or hyphens, starting with a letter or digit"
        );
        ensure!(!content.trim().is_empty(), "provide the text of SKILL.md");
        let mut after = content.replace("\r\n", "\n");
        if !after.ends_with('\n') {
            after.push('\n');
        }
        let relative = format!("{name}/SKILL.md");
        let _guard = lock();
        let before = read(&root, &relative)?;
        Ok(Self {
            root,
            relative,
            before,
            after,
        })
    }

    pub(crate) fn apply(self) -> Result<()> {
        let _guard = lock();
        let root = &self.root;
        let relative = &self.relative;
        ensure!(
            read(root, relative)? == self.before,
            "The skill changed during review. Check it and propose again."
        );
        fronde_fs::create_dir_all(root)?;
        if !root.join(".git").exists() {
            checked(root, &["init", "--quiet"])?;
        }
        let head = git::run(root, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
        if head.status.code() == Some(1) {
            checked(root, &["add", "-A"])?;
            if !checked(root, &["diff", "--cached", "--name-only"])?
                .stdout
                .is_empty()
            {
                checked(root, &["commit", "--quiet", "-m", "Import existing skills"])?;
            }
        } else {
            success(head)?;
        }
        ensure!(
            checked(
                root,
                &[
                    "status",
                    "--porcelain",
                    "--untracked-files=all",
                    "--ignored",
                    "--",
                    relative
                ]
            )?
            .stdout
            .is_empty(),
            "commit or restore local changes to {relative} in the skills repository, then propose again"
        );

        let path = root.join(relative);
        fronde_fs::create_dir_all(path.parent().expect("a skill has a directory"))?;
        fronde_fs::write_atomic(&path, &self.after)?;
        if let Err(error) = commit(root, relative, self.before.is_none()) {
            match &self.before {
                Some(before) => fronde_fs::write_atomic(&path, before),
                None => fs::remove_file(&path),
            }
            .context("cannot restore the skill after the Git commit failed")?;
            if self.before.is_none() {
                checked(
                    root,
                    &[
                        "rm",
                        "--cached",
                        "--force",
                        "--ignore-unmatch",
                        "--",
                        relative,
                    ],
                )?;
            }
            return Err(error);
        }
        Ok(())
    }
}

fn commit(root: &Path, relative: &str, new: bool) -> Result<()> {
    if new {
        checked(root, &["add", "--intent-to-add", "--force", "--", relative])?;
    }
    let message = format!("Update {relative}");
    checked(
        root,
        &[
            "commit", "--quiet", "--only", "-m", &message, "--", relative,
        ],
    )?;
    Ok(())
}

fn checked(root: &Path, arguments: &[&str]) -> Result<Output> {
    success(git::run(root, arguments).context("install Git and put it on the node's PATH")?)
}

fn success(output: Output) -> Result<Output> {
    ensure!(
        output.status.success(),
        "Git failed in the skills repository ({}). Check its status and permissions.",
        output.status
    );
    Ok(output)
}

fn read(root: &Path, relative: &str) -> Result<Option<String>> {
    let path = root.join(relative);
    for directory in [root, path.parent().expect("a skill has a directory")] {
        match fs::symlink_metadata(directory) {
            Ok(entry) => ensure!(
                entry.is_dir(),
                "restore {directory:?} as a regular directory"
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    match fs::symlink_metadata(&path) {
        Ok(entry) => {
            ensure!(entry.is_file(), "restore {path:?} as a regular file");
            Ok(Some(fs::read_to_string(path)?))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}
