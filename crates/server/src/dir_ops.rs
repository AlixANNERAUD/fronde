//! File operations through open directory descriptors, for directories an agent can write: a
//! link it plants never leads Fronde outside them.

use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fchmod, fstat, fsync, mkdirat, open, openat, renameat,
    statat, unlinkat,
};
use rustix::io::Errno;
use secrecy::zeroize::Zeroizing;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::Path;

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(crate) fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    Ok(open(path, DIR_FLAGS, Mode::empty())?)
}

pub(crate) fn open_subdir(parent: BorrowedFd<'_>, name: &str) -> io::Result<OwnedFd> {
    match mkdirat(parent, name, Mode::from_raw_mode(0o700)) {
        Ok(()) => {}
        Err(error) if error == rustix::io::Errno::EXIST => {}
        Err(error) => return Err(error.into()),
    }
    let dir = openat(parent, name, DIR_FLAGS, Mode::empty())?;
    if fstat(&dir)?.st_mode & 0o7777 != 0o700 {
        fchmod(&dir, Mode::from_raw_mode(0o700))?;
    }
    Ok(dir)
}

pub(crate) fn remove_entry(
    parent: BorrowedFd<'_>,
    directory: &Path,
    name: &CStr,
) -> anyhow::Result<()> {
    remove_tree(parent, name).map_err(|error| {
        let path = directory.join(name.to_string_lossy().as_ref());
        let message = if matches!(
            error.raw_os_error().map(Errno::from_raw_os_error),
            Some(Errno::MFILE | Errno::NFILE)
        ) {
            format!(
                "cannot remove {}: Fronde ran out of file descriptors, possibly because the agent left a very deep directory tree. Delete {} by hand",
                path.display(),
                path.display()
            )
        } else {
            format!("cannot remove {}", path.display())
        };
        anyhow::Error::new(error).context(message)
    })
}

fn remove_tree(parent: BorrowedFd<'_>, name: &CStr) -> io::Result<()> {
    let Some(directory) = open_for_removal(parent, name)? else {
        return Ok(());
    };
    let mut stack = vec![directory];
    // Descend through the open descriptors and remove each directory after its children.
    while let Some(directory) = stack.last_mut() {
        if let Some(child) = directory.children.next() {
            if let Some(child_directory) = open_for_removal(directory.handle.as_fd(), &child)? {
                stack.push(child_directory);
            }
        } else {
            let directory = stack.pop().expect("the stack has a directory");
            let parent = stack.last().map_or(parent, |entry| entry.handle.as_fd());
            unlinkat(parent, directory.name, AtFlags::REMOVEDIR)?;
        }
    }
    Ok(())
}

struct DirectoryToRemove {
    handle: OwnedFd,
    name: CString,
    children: std::vec::IntoIter<CString>,
}

fn open_for_removal(parent: BorrowedFd<'_>, name: &CStr) -> io::Result<Option<DirectoryToRemove>> {
    match unlinkat(parent, name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => return Ok(None),
        Err(Errno::ISDIR | Errno::PERM) => {}
        Err(error) => return Err(error.into()),
    }
    let handle = openat(parent, name, DIR_FLAGS, Mode::empty())?;
    let mut children = Vec::new();
    // Read all names first because removing children can affect directory iteration.
    for entry in Dir::read_from(&handle)? {
        let entry = entry?;
        let child = entry.file_name();
        if child.to_bytes() != b"." && child.to_bytes() != b".." {
            children.push(child.to_owned());
        }
    }
    Ok(Some(DirectoryToRemove {
        handle,
        name: name.to_owned(),
        children: children.into_iter(),
    }))
}

/// The content of the regular file `name` in `parent`, at most `limit` bytes; `None` when there
/// is none. A link, anything but a regular file or a larger file is an error.
pub(crate) fn read(
    parent: BorrowedFd<'_>,
    name: &str,
    limit: u64,
) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(Errno::NOENT) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if FileType::from_raw_mode(fstat(&fd)?.st_mode) != FileType::RegularFile {
        return Err(io::Error::other("not a regular file"));
    }
    let mut content = Zeroizing::new(Vec::new());
    File::from(fd).take(limit + 1).read_to_end(&mut content)?;
    if u64::try_from(content.len()).unwrap_or(u64::MAX) > limit {
        return Err(io::Error::other("the file is too large"));
    }
    Ok(Some(content))
}

pub(crate) fn write_atomic(
    parent: BorrowedFd<'_>,
    directory: &Path,
    name: &CStr,
    content: &[u8],
) -> anyhow::Result<()> {
    match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(entry) if FileType::from_raw_mode(entry.st_mode) == FileType::Directory => {
            remove_entry(parent, directory, name)?;
        }
        Ok(_) | Err(Errno::NOENT) => {}
        Err(error) => return Err(error.into()),
    }
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).map_err(io::Error::other)?;
    let temp = format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        u64::from_ne_bytes(random)
    );
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = openat(parent, &temp, flags, Mode::from_raw_mode(0o600))?;
    let result = (|| -> io::Result<()> {
        fchmod(&fd, Mode::from_raw_mode(0o600))?;
        let mut file = File::from(fd);
        file.write_all(content)?;
        file.sync_all()?;
        drop(file);
        renameat(parent, &temp, parent, name)?;
        fsync(parent)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = unlinkat(parent, &temp, AtFlags::empty());
    }
    Ok(result?)
}
