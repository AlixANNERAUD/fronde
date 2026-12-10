//! The secret store: one way in for the secrets of cards and of `fronde secret`, each with a
//! lifetime. The lifetime decides where a secret lives. One that ends within 24 hours is held in
//! memory only (`ephemeral`), behind an opaque reference, for one conversation and one asker, and
//! never touches the disk. One that lives longer, or does not end, is sealed in `fronde.db`
//! ([`crate::secrets`]) under a name, for one origin. A secret stored by name is always sealed,
//! however short its life: another process reads it.

pub use crate::ephemeral::{EphemeralScope, RefError, SecretRef};

use crate::ephemeral::{self, EphemeralSecrets};
use crate::master_key::{Backend, Backends, MasterKey};
use crate::secrets::{self, Listed, SOURCES};
use anyhow::{Context as _, bail};
use chrono::{DateTime, SubsecRound as _, Utc};
use sea_orm::DatabaseConnection;
use secrecy::SecretString;
use std::sync::Arc;
use std::time::Duration;

/// How long a single-use secret waits to be used.
pub const ONCE_LIFETIME: Duration = ephemeral::DEFAULT_TTL;
/// The longest a secret lives in memory only: a longer one is sealed.
pub const MAX_IN_MEMORY: Duration = ephemeral::MAX_TTL;
/// The longest lifetime of a secret that ends: ten years.
pub const MAX_LIFETIME: Duration = Duration::from_secs(3650 * 24 * 60 * 60);

/// How long a secret lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
    /// Used once, within [`ONCE_LIFETIME`].
    Once,
    /// Used as often as wanted until this long from now.
    For(Duration),
    /// Kept until removed.
    Always,
}

/// The name and the canonical origin a sealed secret is stored under.
#[derive(Clone, Copy, Debug)]
pub struct Label<'a> {
    pub name: &'a str,
    pub origin: &'a str,
}

/// Where a secret was put.
pub enum Kept {
    /// In memory, behind `reference`.
    Memory {
        reference: SecretRef,
        expires_at: DateTime<Utc>,
        single_use: bool,
    },
    Sealed(Seal),
}

/// A secret sealed in the database.
pub struct Seal {
    /// When it ends; `None`: it is kept until removed.
    pub expires_at: Option<DateTime<Utc>>,
    /// The master key that sealed it.
    pub key: Arc<MasterKey>,
    /// This secret was the first: its key was made now.
    pub key_created: bool,
}

/// The secrets of this Fronde process: those it holds in memory, and those sealed in its
/// database.
pub struct SecretStore {
    db: DatabaseConnection,
    backends: Backends,
    memory: EphemeralSecrets,
}

impl SecretStore {
    pub fn new(db: DatabaseConnection, backends: Backends) -> Self {
        Self {
            db,
            backends,
            memory: EphemeralSecrets::new(),
        }
    }

    /// Keeps `value` for `lifetime`: in memory for `scope` when it ends within
    /// [`MAX_IN_MEMORY`], else sealed under `label`, which a longer lifetime needs.
    pub async fn put(
        &self,
        scope: EphemeralScope,
        label: Option<Label<'_>>,
        value: SecretString,
        lifetime: Lifetime,
    ) -> anyhow::Result<Kept> {
        let (held, single_use) = match lifetime {
            Lifetime::Once => (ONCE_LIFETIME, true),
            Lifetime::For(duration) if duration <= MAX_IN_MEMORY => (duration, false),
            Lifetime::For(_) | Lifetime::Always => {
                let label = label.context(
                    "a secret kept for more than 24 hours needs a name and an origin to be \
                     sealed under",
                )?;
                let duration = match lifetime {
                    Lifetime::For(duration) => Some(duration),
                    _ => None,
                };
                let seal = self
                    .seal(label.name, label.origin, &value, duration)
                    .await?;
                return Ok(Kept::Sealed(seal));
            }
        };
        let (reference, expires_at) = self.memory.put(scope, value, held, single_use)?;
        Ok(Kept::Memory {
            reference,
            expires_at,
            single_use,
        })
    }

    /// Seals `value` under `name` for `origin` (canonical), to end `lifetime` from now or never,
    /// replacing any earlier value and its expiry. The first secret also makes the master key.
    pub async fn seal(
        &self,
        name: &str,
        origin: &str,
        value: &SecretString,
        lifetime: Option<Duration>,
    ) -> anyhow::Result<Seal> {
        let expires_at = lifetime.map(expiry).transpose()?;
        let (key, key_created) = secrets::store_expiring(
            &self.db,
            &self.backends,
            SOURCES,
            name,
            origin,
            value,
            expires_at,
        )
        .await?;
        Ok(Seal {
            expires_at,
            key,
            key_created,
        })
    }

    /// Where `backend` keeps the master key, in words.
    pub fn key_place(&self, backend: Backend) -> String {
        self.backends.place(backend)
    }

    /// The value behind `reference`, for a consumer acting in `scope`. A single-use secret is
    /// removed by this call. Any refusal is the same [`RefError`].
    ///
    /// No tool takes a reference yet. The first one must refuse it in a thread's turn of wake
    /// origin (`Assistant::turn_and_wake`), as a secret card is refused there: that turn follows
    /// a sub-agent's text, not the owner's, and a reference given earlier in the conversation
    /// still works in it.
    pub fn take(&self, reference: &str, scope: &EphemeralScope) -> Result<SecretString, RefError> {
        self.memory.take(reference, scope)
    }

    /// Forgets the secret held in memory behind `reference`; true if there was one.
    pub fn forget(&self, reference: &str) -> bool {
        self.memory.forget(reference)
    }

    /// Forgets every secret held in memory for the conversation `topic`; returns how many.
    pub fn forget_topic(&self, topic: &str) -> usize {
        self.memory.forget_topic(topic)
    }

    /// Forgets every secret held in memory: at shutdown.
    pub fn clear_memory(&self) {
        self.memory.clear();
    }

    /// How many secrets are held in memory.
    pub fn held_in_memory(&self) -> usize {
        self.memory.len()
    }

    /// Wipes the expired secrets held in memory and deletes the expired sealed ones.
    pub async fn purge_expired(&self) -> anyhow::Result<()> {
        self.memory.sweep();
        secrets::purge_expired(&self.db).await?;
        Ok(())
    }

    /// The sealed secrets, by name, without their values. Deletes the expired ones.
    pub async fn list(&self) -> anyhow::Result<Vec<Listed>> {
        secrets::purge_expired(&self.db).await?;
        secrets::list(&self.db, SOURCES).await
    }

    /// The origin the secret `name` is sealed for, if one is and has not expired.
    pub async fn stored_origin(&self, name: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .list()
            .await?
            .into_iter()
            .find(|listed| listed.name == name)
            .map(|listed| listed.origin))
    }

    /// Removes the sealed secret `name`; true if there was one that had not expired.
    pub async fn remove(&self, name: &str) -> anyhow::Result<bool> {
        secrets::purge_expired(&self.db).await?;
        secrets::remove(&self.db, SOURCES, name).await
    }
}

/// When a secret that lives `lifetime` from now ends, in whole seconds.
fn expiry(lifetime: Duration) -> anyhow::Result<DateTime<Utc>> {
    if lifetime.is_zero() || lifetime > MAX_LIFETIME {
        bail!("a secret that ends lives more than 0 and at most 3650 days, not {lifetime:?}");
    }
    chrono::Duration::from_std(lifetime)
        .ok()
        .and_then(|lifetime| Utc::now().checked_add_signed(lifetime))
        .map(|at| at.trunc_subsecs(0))
        .context("the secret's lifetime is too long")
}
