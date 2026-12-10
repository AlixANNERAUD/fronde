//! The signed Firefox package that the node serves. The owner signs it; the node only reads it.

use std::path::PathBuf;

/// Where `web-ext sign` writes the packages in a checkout.
const SIGNED_PACKAGES: &str = "extension/dist/signed";

pub(super) struct Package {
    /// `[browser] firefox_package`.
    configured: Option<PathBuf>,
    /// `FRONDE_EXTENSION_ROOT`, else [`SIGNED_PACKAGES`].
    directory: PathBuf,
}

impl Package {
    pub(super) fn new(configured: Option<PathBuf>) -> Self {
        let directory = std::env::var_os("FRONDE_EXTENSION_ROOT")
            .map_or_else(|| SIGNED_PACKAGES.into(), PathBuf::from);
        Self {
            configured,
            directory,
        }
    }

    /// The package to serve now. Looked up at each call: the owner can sign while the node runs.
    pub(super) fn path(&self) -> Option<PathBuf> {
        match &self.configured {
            Some(file) => regular_file(file).then(|| file.clone()),
            None => newest_package(&self.directory),
        }
    }
}

/// A regular file itself, not a symbolic link: a link in the package directory could name any
/// file the node can read, such as its master key.
fn regular_file(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

/// `web-ext sign` names each package after its version and keeps the older ones.
fn newest_package(directory: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(directory)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "xpi"))
        .max_by_key(|path| path.metadata().and_then(|file| file.modified()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn the_newest_signed_package_wins() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(newest_package(directory.path()), None);
        for (name, age) in [("old.xpi", 120), ("new.xpi", 60), ("notes.txt", 0)] {
            let file = std::fs::File::create(directory.path().join(name)).unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(age))
                .unwrap();
        }
        assert_eq!(
            newest_package(directory.path()),
            Some(directory.path().join("new.xpi"))
        );
    }

    #[test]
    fn links_and_directories_are_never_packages() {
        let directory = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("master.key");
        std::fs::write(&secret, "secret").unwrap();
        std::os::unix::fs::symlink(&secret, directory.path().join("evil.xpi")).unwrap();
        std::fs::create_dir(directory.path().join("folder.xpi")).unwrap();
        assert_eq!(newest_package(directory.path()), None);

        let link = directory.path().join("configured.xpi");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert_eq!(Package::with(Some(link), directory.path()).path(), None);
        let file = directory.path().join("real.xpi");
        std::fs::write(&file, "package").unwrap();
        assert_eq!(
            Package::with(Some(file.clone()), directory.path()).path(),
            Some(file)
        );
    }

    impl Package {
        fn with(configured: Option<PathBuf>, directory: &std::path::Path) -> Self {
            Self {
                configured,
                directory: directory.to_path_buf(),
            }
        }
    }
}
