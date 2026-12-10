//! Reads below a folder that an agent writes. `cap-std` resolves each path from an open
//! directory: `..`, an absolute path and a symbolic link that leads outside are refused by
//! construction, even when the agent changes the folder during the read. A link that stays inside
//! is followed. Only regular files with one name and directories are served: a FIFO or a device
//! could block or act on a read, and a hard link could be a second name of a file elsewhere.
//!
//! The working folder itself and the directories above it, below the data directory, are never
//! reached through a link.

use cap_fs_ext::{DirExt as _, MetadataExt as _};
use cap_std::ambient_authority;
use cap_std::fs::{Dir, Metadata, OpenOptions};
use chrono::{DateTime, Utc};
use fronde_protocol::{FileEntry, FileKind};
use std::fs::File;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

/// Why a path is not served.
#[derive(Debug)]
pub(super) enum Refused {
    NotFound,
    /// A link that leads outside, a hard-linked file, something that is neither a file nor a
    /// directory, or a file that Fronde may not read.
    Special,
    TooLarge,
    Failed(io::Error),
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        // A link that points to itself, on the way to a directory or as one.
        #[cfg(unix)]
        if rustix::io::Errno::from_io_error(&error) == Some(rustix::io::Errno::LOOP) {
            return Self::NotFound;
        }
        match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidFilename => {
                Self::NotFound
            }
            // `cap-std` answers this to a path that would leave the folder.
            ErrorKind::PermissionDenied => Self::Special,
            _ => Self::Failed(error),
        }
    }
}

/// The directory `folder` below `data`, which the owner chose and the system resolves.
fn working_folder(data: &Path, folder: &Path) -> Result<Dir, Refused> {
    let mut at = Dir::open_ambient_dir(data, ambient_authority())?;
    for component in folder.components() {
        let Component::Normal(name) = component else {
            return Err(Refused::NotFound);
        };
        // The agent may have put a link there.
        if !at.symlink_metadata(name)?.is_dir() {
            return Err(Refused::NotFound);
        }
        at = at.open_dir_nofollow(name)?;
    }
    Ok(at)
}

fn kind(metadata: &Metadata) -> FileKind {
    if metadata.is_dir() {
        FileKind::Folder
    } else if !metadata.is_file() {
        FileKind::Other
    } else if hard_linked(metadata) {
        FileKind::Link
    } else {
        FileKind::File
    }
}

/// Only Unix says it of every metadata; [`open`] asks the open file on every system.
#[cfg(unix)]
fn hard_linked(metadata: &Metadata) -> bool {
    metadata.nlink() > 1
}

#[cfg(not(unix))]
fn hard_linked(_metadata: &Metadata) -> bool {
    false
}

/// The entries of a folder, at most `most`, and whether there are more. A working folder that no
/// agent made yet is empty.
pub(super) fn list(
    data: &Path,
    folder: &Path,
    parts: &[String],
    most: usize,
) -> Result<(Vec<FileEntry>, bool), Refused> {
    let root = match working_folder(data, folder) {
        Ok(root) => root,
        Err(Refused::NotFound)
            if parts.is_empty() && data.join(folder).symlink_metadata().is_err() =>
        {
            return Ok((Vec::new(), false));
        }
        Err(refused) => return Err(refused),
    };
    let below: PathBuf = parts.iter().collect();
    let read = if parts.is_empty() {
        root.entries()?
    } else {
        root.read_dir(&below)?
    };
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in read {
        let entry = entry?;
        if entries.len() == most {
            truncated = true;
            break;
        }
        let name = entry.file_name();
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            // Removed since it was read.
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        // A link shows as what it leads to, when that is inside the folder.
        let metadata = if metadata.is_symlink() {
            root.metadata(below.join(&name)).ok()
        } else {
            Some(metadata)
        };
        // No request can name what is not UTF-8.
        let kind = match (&metadata, name.to_str()) {
            (_, None) => FileKind::Other,
            (None, _) => FileKind::Link,
            (Some(metadata), _) => kind(metadata),
        };
        let metadata = metadata.filter(|_| kind == FileKind::File || kind == FileKind::Folder);
        entries.push(FileEntry {
            name: name.to_string_lossy().into_owned(),
            kind,
            size: metadata
                .as_ref()
                .filter(|_| kind == FileKind::File)
                .map_or(0, Metadata::len),
            modified: metadata
                .and_then(|metadata| metadata.modified().ok())
                .map(|time| DateTime::<Utc>::from(time.into_std())),
        });
    }
    entries.sort_by_cached_key(|entry| {
        (
            entry.kind != FileKind::Folder,
            entry.name.to_lowercase(),
            entry.name.clone(),
        )
    });
    Ok((entries, truncated))
}

/// The regular file at `parts` below the working folder, open for reading, and its size.
pub(super) fn open(data: &Path, folder: &Path, parts: &[String]) -> Result<(File, u64), Refused> {
    let root = working_folder(data, folder)?;
    let below: PathBuf = parts.iter().collect();
    // Looked at before the open, so that nothing but a regular file is opened.
    if kind(&root.metadata(&below)?) != FileKind::File {
        return Err(Refused::Special);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    // Opening a FIFO that took the file's place does not wait for a writer.
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
    }
    let file = root.open_with(&below, &options)?;
    // Again on what was opened: the agent may have replaced it meanwhile.
    let metadata = file.metadata()?;
    if kind(&metadata) != FileKind::File || metadata.nlink() > 1 {
        return Err(Refused::Special);
    }
    Ok((file.into_std(), metadata.len()))
}
