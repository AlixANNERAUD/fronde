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
            Some(file) => file.is_file().then(|| file.clone()),
            None => newest_package(&self.directory),
        }
    }
}

/// `web-ext sign` names each package after its version and keeps the older ones.
fn newest_package(directory: &std::path::Path) -> Option<PathBuf> {
    std::fs::read_dir(directory)
        .ok()?
        .flatten()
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
}
