//! The secrets stored in `fronde.db` for a source's credentials (`{ stored = "name" }`), still
//! sealed, with the master key that opens them.

use crate::origin::Origin;
use crate::source::Waiting;
use anyhow::Context;
use fronde_db::master_key::{Backend, Backends, MasterKey};
use fronde_db::secrets::{Expired, Sealed};
use secrecy::SecretString;
use std::sync::Arc;

/// Store binding for the environment of one command source. This value is never a URL.
pub fn stdio_binding(source: &str) -> String {
    format!("stdio:{source}")
}

/// The secrets stored for components' credentials and upstream servers' tokens, still sealed, and the master key that opens
/// them. Nothing is opened until [`prepare`] needs one: the fields are private, so that only
/// [`StoredSecrets::load`] fills them and only `prepare` opens a secret from them.
#[derive(Debug, Clone, Default)]
pub struct StoredSecrets {
    /// `None` when nothing is stored and there is no key file.
    key: Option<Arc<MasterKey>>,
    sealed: Vec<Sealed>,
    /// The secrets that expired and were deleted, which a refusal says.
    expired: Vec<Expired>,
}

impl StoredSecrets {
    /// The rows of `db` in the `sources` scope, and the master key from `backends`, checked
    /// against `db`: a key that did not seal them, or no key while secrets are stored, is an
    /// error. Writes only to delete the secrets that expired.
    pub async fn load(
        db: &fronde_db::DatabaseConnection,
        backends: &Backends,
    ) -> anyhow::Result<Self> {
        fronde_db::secrets::purge_expired(db).await?;
        let key = backends.load(db).await?;
        let sealed = fronde_db::secrets::load_sealed(db, fronde_db::secrets::SOURCES).await?;
        let expired = fronde_db::secrets::purged(db, fronde_db::secrets::SOURCES).await?;
        Ok(Self {
            key,
            sealed,
            expired,
        })
    }

    /// [`StoredSecrets::load`] from `recorded`, `sealed` and `expired`, read with the database
    /// before it was let go: only the key comes from `backends` now, which may take seconds (a
    /// keychain).
    pub async fn load_recorded(
        recorded: &fronde_db::master_key::Recorded,
        sealed: Vec<Sealed>,
        expired: Vec<Expired>,
        backends: &Backends,
    ) -> anyhow::Result<Self> {
        let key = backends.load_recorded(recorded).await?;
        Ok(Self {
            key,
            sealed,
            expired,
        })
    }

    /// Where the master key came from, if one was read.
    pub fn key_backend(&self) -> Option<Backend> {
        self.key.as_ref().map(|key| key.backend())
    }

    /// The secret `name` as expired, if it has, its row deleted or not.
    pub fn expired(&self, name: &str) -> Option<Expired> {
        match self.sealed.iter().find(|s| s.name == name) {
            Some(sealed) => sealed.expired(),
            None => self.expired.iter().find(|e| e.name == name).cloned(),
        }
    }

    /// Whether a secret named `name` is stored, for any origin, and has not expired.
    pub fn is_stored(&self, name: &str) -> bool {
        self.sealed
            .iter()
            .any(|s| s.name == name && s.expired().is_none())
    }

    /// The value of the secret `name`, which must have been stored for `origin`. A secret not
    /// stored yet, or stored for another origin, is [`Waiting`]: `fronde secret set` fixes it
    /// while Fronde runs.
    pub fn open(&self, name: &str, origin: &Origin) -> anyhow::Result<SecretString> {
        self.open_bound(name, &origin.to_string())
    }

    /// A command has no network origin. It can only open secrets stored for its source name.
    pub fn open_for_stdio(&self, name: &str, source: &str) -> anyhow::Result<SecretString> {
        self.open_bound(name, &stdio_binding(source))
    }

    fn open_bound(&self, name: &str, binding: &str) -> anyhow::Result<SecretString> {
        let set = format!(
            "`fronde secret set {name} --origin {binding} --config <your fronde.toml>`, the value \
             on standard input"
        );
        if let Some(expired) = self.expired(name) {
            let mut message = expired.message(binding);
            // Only where a card could keep it: for an origin, not an account's token, under a
            // name that `user_secret` takes.
            if !binding.starts_with("stdio:")
                && binding != crate::config::CLAUDE_ORIGIN
                && crate::config::is_valid_name(name)
            {
                message.push_str(", or let the agent ask for it with user_secret and remember");
            }
            return Err(Waiting(message).into());
        }
        let Some(sealed) = self.sealed.iter().find(|s| s.name == name) else {
            return Err(Waiting(format!(
                "no secret named {name} is stored; store it with {set}"
            ))
            .into());
        };
        let stored = if sealed.origin.starts_with("stdio:") {
            sealed.origin.clone()
        } else {
            Origin::parse(&sealed.origin).with_context(|| {
                format!("the stored secret {name} has an unreadable origin; store it again with {set}")
            })?.to_string()
        };
        if stored != binding {
            return Err(Waiting(format!(
                "the stored secret {name} is for {stored}, not {binding}, and a stored secret goes \
                 only to its own origin; store it again for {binding} with {set}, or name the \
                 secret stored for {binding}"
            ))
            .into());
        }
        // The key is read before the rows: a first secret stored in between leaves a row without
        // its key, which the next try reads.
        let Some(key) = self.key.as_deref() else {
            return Err(Waiting(format!(
                "the stored secret {name} was stored while Fronde read the stored secrets; \
                 trying again"
            ))
            .into());
        };
        sealed.open(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_command_secret_opens_only_for_its_source() {
        let directory = tempfile::tempdir().unwrap();
        let db = fronde_db::open(directory.path()).await.unwrap();
        let backends = Backends::file(directory.path().join("master.key"));
        fronde_db::secrets::store(
            &db,
            &backends,
            fronde_db::secrets::SOURCES,
            "token",
            &stdio_binding("first"),
            &"value".into(),
        )
        .await
        .unwrap();
        let store = StoredSecrets::load(&db, &backends).await.unwrap();
        assert!(store.open_for_stdio("token", "first").is_ok());
        assert!(store.open_for_stdio("token", "second").is_err());
        assert!(
            store
                .open("token", &Origin::parse("https://first.example").unwrap())
                .is_err()
        );
    }

    /// An expired secret is refused as expired, with how to fix it, whether its row is still
    /// there or already purged, and loading purges it.
    #[tokio::test]
    async fn an_expired_secret_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let backends = Backends::file(dir.path().join("master.key"));
        let origin = "https://cloud.example";
        fronde_db::secrets::store_expiring(
            &db,
            &backends,
            fronde_db::secrets::SOURCES,
            "api",
            origin,
            &"value".into(),
            Some(chrono::Utc::now() - chrono::Duration::seconds(1)),
        )
        .await
        .unwrap();
        let unpurged = StoredSecrets::load_recorded(
            &backends.record(&db).await.unwrap(),
            fronde_db::secrets::load_sealed(&db, fronde_db::secrets::SOURCES)
                .await
                .unwrap(),
            Vec::new(),
            &backends,
        )
        .await
        .unwrap();
        let loaded = StoredSecrets::load(&db, &backends).await.unwrap();
        for secrets in [unpurged, loaded] {
            assert!(!secrets.is_stored("api"));
            let e = secrets
                .open("api", &Origin::parse(origin).unwrap())
                .unwrap_err();
            assert!(e.downcast_ref::<Waiting>().is_some(), "{e:#}");
            let text = e.to_string();
            for part in [
                "the stored secret api expired on ",
                "fronde secret set api --origin https://cloud.example",
                "user_secret and remember",
            ] {
                assert!(text.contains(part), "{text}");
            }
        }
        assert!(
            fronde_db::secrets::load_sealed(&db, fronde_db::secrets::SOURCES)
                .await
                .unwrap()
                .is_empty()
        );
    }

    /// A row read without its key, as when a first secret is stored between the read of the key
    /// and the read of the rows, is waited for: the next try reads both.
    #[tokio::test]
    async fn a_row_without_its_key_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let file = dir.path().join("master.key");
        let (key, _) = fronde_db::master_key::load_or_create(&db, &file)
            .await
            .unwrap();
        let origin = "https://cloud.example";
        let value = secrecy::SecretString::from("value".to_owned());
        fronde_db::secrets::set(
            &db,
            &key,
            fronde_db::secrets::SOURCES,
            "api",
            origin,
            &value,
        )
        .await
        .unwrap();
        let secrets = StoredSecrets {
            key: None,
            sealed: fronde_db::secrets::load_sealed(&db, fronde_db::secrets::SOURCES)
                .await
                .unwrap(),
            expired: Vec::new(),
        };
        let e = secrets
            .open("api", &Origin::parse(origin).unwrap())
            .unwrap_err();
        assert!(e.downcast_ref::<Waiting>().is_some(), "{e:#}");
        let loaded = StoredSecrets::load(&db, &Backends::file(&file))
            .await
            .unwrap();
        assert!(loaded.open("api", &Origin::parse(origin).unwrap()).is_ok());
    }
}
