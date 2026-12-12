//! Only the registered directory, opened from the node's data directory. No link, Git
//! configuration, hook, filter, or global ignore file participates in this walk.

use super::{Binding, MAX_FILE, Patch, allowed_part, source};
use crate::redact::Needles;
use crate::threads::thread_dirs;
use anyhow::{Result, ensure};
use cap_fs_ext::{DirExt as _, FollowSymlinks, MetadataExt as _, OpenOptionsFollowExt as _};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, Metadata, OpenOptions, OpenOptionsExt as _};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read as _};
use std::path::{Component, Path};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const ENTRIES: usize = 4_096;
const BYTES: usize = 16 * 1024 * 1024;
const IGNORE_BYTES: usize = 32 * 1024;

pub(super) struct Snapshot {
    // Pin the original directory through the prompt so a new directory cannot reuse its inode.
    _root: Dir,
    files: Files,
}

#[derive(Default)]
struct Files {
    // A name that is present but off limits is not a deletion, nor is anything below it.
    entries: BTreeMap<String, Option<String>>,
    ignores: BTreeMap<String, String>,
}

struct Scan<'a> {
    files: Files,
    entries: usize,
    bytes: usize,
    rules: usize,
    filters: Vec<Gitignore>,
    started: Instant,
    cancel: Option<&'a CancellationToken>,
}

fn open(data: &Path, binding: &Binding) -> Result<Dir> {
    let path = thread_dirs(data, binding.thread).work.join("checkout");
    let mut at = Dir::open_ambient_dir(data, ambient_authority())?;
    for part in path.strip_prefix(data)?.components() {
        let Component::Normal(name) = part else {
            anyhow::bail!("invalid checkout location");
        };
        at = at.open_dir_nofollow(name)?;
    }
    let metadata = at.dir_metadata()?;
    ensure!(metadata.dev() == binding.checkout_dev && metadata.ino() == binding.checkout_ino);
    Ok(at)
}

pub(super) fn take(
    data: &Path,
    binding: &Binding,
    cancel: Option<&CancellationToken>,
) -> Result<Snapshot> {
    ensure!(cancel.is_none_or(|cancel| !cancel.is_cancelled()));
    let root = open(data, binding)?;
    let mut scan = Scan {
        files: Files::default(),
        entries: ENTRIES,
        bytes: BYTES,
        rules: IGNORE_BYTES,
        filters: Vec::new(),
        started: Instant::now(),
        cancel,
    };
    scan.walk(&root, "", 0)?;
    // The path from the data directory may have changed during the scan.
    open(data, binding)?;
    Ok(Snapshot {
        _root: root,
        files: scan.files,
    })
}

impl Scan<'_> {
    fn walk(&mut self, dir: &Dir, prefix: &str, depth: usize) -> Result<()> {
        ensure!(depth <= 32 && !self.cancel.is_some_and(CancellationToken::is_cancelled));
        let before = dir.dir_metadata()?.modified()?;
        let filters = self.filters.len();
        self.ignores(dir, prefix)?;
        for entry in dir.entries()? {
            ensure!(
                self.entries > 0
                    && self.started.elapsed() < Duration::from_secs(2)
                    && !self.cancel.is_some_and(CancellationToken::is_cancelled)
            );
            self.entries -= 1;
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !allowed_part(&name) {
                continue;
            }
            let path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            ensure!(path.len() <= 1024);
            let meta = dir.symlink_metadata(&name)?;
            if self
                .filters
                .iter()
                .any(|filter| filter.matched(&path, meta.is_dir()).is_ignore())
            {
                continue;
            }
            if meta.is_dir() {
                let child = dir.open_dir_nofollow(&name)?;
                match child.symlink_metadata(".git") {
                    Err(error) if error.kind() == ErrorKind::NotFound => {
                        self.walk(&child, &path, depth + 1)?
                    }
                    Ok(_) => {
                        self.files.entries.insert(path, None);
                    }
                    Err(error) => return Err(error.into()),
                }
            } else if !meta.is_file() || meta.nlink() != 1 {
                self.files.entries.insert(path, None);
            } else if source(&path) {
                let text = if meta.len() <= MAX_FILE as u64 {
                    ensure!(meta.len() <= self.bytes as u64);
                    let bytes = read(dir, &name, &meta)?;
                    self.bytes -= bytes.len();
                    String::from_utf8(bytes).ok()
                } else {
                    None
                };
                self.files.entries.insert(path, text);
            }
        }
        self.filters.truncate(filters);
        ensure!(before == dir.dir_metadata()?.modified()?);
        Ok(())
    }

    /// Parse only text read through the same file descriptor checks as source files. A parent
    /// exclusion remains an exclusion even if a nested ignore file tries to undo it.
    fn ignores(&mut self, dir: &Dir, prefix: &str) -> Result<()> {
        let meta = match dir.symlink_metadata(".gitignore") {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        ensure!(meta.len() <= self.rules as u64);
        let text = String::from_utf8(read(dir, ".gitignore", &meta)?)?;
        self.rules -= text.len();
        let mut builder = GitignoreBuilder::new(prefix);
        // The builder's file reader skips a leading UTF-8 BOM, but here the text came from
        // a checked descriptor, not from the builder opening a file by path.
        for line in text.trim_start_matches('\u{feff}').lines() {
            ensure!(line.len() <= 512);
            builder.add_line(None, line)?;
        }
        self.filters.push(builder.build()?);
        self.files.ignores.insert(prefix.to_owned(), text);
        Ok(())
    }
}

fn read(dir: &Dir, name: &str, expected: &Metadata) -> Result<Vec<u8>> {
    ensure!(expected.is_file() && expected.nlink() == 1);
    let mut options = OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
    let mut file = dir.open_with(name, &options)?;
    let same = |now: Metadata| -> Result<()> {
        ensure!(
            now.is_file()
                && now.nlink() == 1
                && now.dev() == expected.dev()
                && now.ino() == expected.ino()
                && now.len() == expected.len()
                && now.modified()? == expected.modified()?
        );
        Ok(())
    };
    same(file.metadata()?)?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(expected.len() + 1)
        .read_to_end(&mut bytes)?;
    same(file.metadata()?)?;
    ensure!(bytes.len() as u64 == expected.len());
    Ok(bytes)
}

impl Snapshot {
    pub(super) fn compare(self, after: Self, needles: &[&Needles]) -> Patch {
        // A changed exclusion must not publish the previously hidden contents or invent a deletion.
        if self.files.ignores != after.files.ignores {
            return Patch::unavailable();
        }
        let old = &self.files.entries;
        let new = &after.files.entries;
        let paths: BTreeSet<_> = old.keys().chain(new.keys()).collect();
        let mut patch = Patch::default();
        for path in paths {
            if old.get(path) == new.get(path) {
                continue;
            }
            if Path::new(path)
                .ancestors()
                .filter_map(Path::to_str)
                .any(|part| {
                    matches!(old.get(part), Some(None)) || matches!(new.get(part), Some(None))
                })
            {
                patch.partial = true;
                continue;
            }
            patch.add(
                path,
                old.get(path).and_then(Option::as_deref),
                new.get(path).and_then(Option::as_deref),
                needles,
            );
        }
        patch
    }
}
