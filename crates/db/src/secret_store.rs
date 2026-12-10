//! The secret store: one way in for the secrets of cards and of `fronde secret`, each with a
//! lifetime. The lifetime decides where a secret lives. One that ends within 24 hours is held in
//! memory only (`ephemeral`), behind an opaque reference, for one conversation and one asker, and
//! never touches the disk. One that lives longer, or does not end, is sealed in `fronde.db`
//! ([`crate::secrets`]) under a name, for one origin. A secret stored by name is always sealed,
//! however short its life: another process reads it.
//!
//! A service's credential is kept at a [`Place`] instead, which only this process reads, so the
//! same rule applies to it: 24 hours or less, in memory only; longer, or no end, sealed. For one
//! held in memory the database keeps a note of its end, never its value, so that a lookup can
//! tell a credential that is gone from one that never was.

pub use crate::ephemeral::{EphemeralScope, RefError, SecretRef};

use crate::ephemeral::{self, EphemeralSecrets, Reservation};
use crate::master_key::{Backend, Backends, KeyLock, MasterKey};
use crate::secrets::{self, Listed, SOURCES};
use anyhow::{Context as _, bail, ensure};
use chrono::{DateTime, SubsecRound as _, Utc};
use sea_orm::{DatabaseConnection, DatabaseTransaction};
use secrecy::SecretString;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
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

/// The `kv` scope of the notes of the secrets held in memory at a place, before their scope.
const HELD_SCOPE: &str = "secrets.memory:";

/// Where a secret of a service is kept: the scope and name that its sealed row has, or would
/// have.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub scope: &'a str,
    pub name: &'a str,
}

/// What is at a [`Place`].
#[derive(Clone, Debug)]
pub enum Placed<T> {
    /// Nothing was ever put there, or it was removed.
    Absent,
    Kept(T),
    /// It ended at this time.
    Expired(DateTime<Utc>),
    /// It was held in memory only, and Fronde restarted before its end.
    Lost,
}

/// How long what is at a place stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// When it ends; `None`: it is kept until removed.
    pub expires_at: Option<DateTime<Utc>>,
    /// Held in memory only: a restart loses it.
    pub in_memory: bool,
}

/// A write to one or more places, all with the same lifetime: the database part goes in the
/// caller's transaction ([`Placing::write`]), the memory part follows its commit
/// ([`Placing::committed`]). No other such write runs meanwhile.
pub(crate) struct Placing<'a> {
    store: &'a SecretStore,
    expires_at: Option<DateTime<Utc>>,
    /// The master key for a sealed secret; `None`: the secret is held in memory.
    sealing: Option<(KeyLock, Arc<MasterKey>)>,
    _order: tokio::sync::MutexGuard<'a, ()>,
}

impl Placing<'_> {
    pub(crate) async fn write(
        &self,
        transaction: &DatabaseTransaction,
        place: Place<'_>,
        origin: &str,
        value: &SecretString,
    ) -> anyhow::Result<()> {
        let notes = format!("{HELD_SCOPE}{}", place.scope);
        if let Some((_, key)) = &self.sealing {
            secrets::set_in(
                transaction,
                key,
                place.scope,
                place.name,
                origin,
                value,
                self.expires_at,
            )
            .await?;
            crate::kv::delete(transaction, &notes, place.name)
                .await
                .context("cannot forget the credential held in memory")?;
            return Ok(());
        }
        let end = self
            .expires_at
            .context("a secret held in memory has an end")?;
        // An older sealed value would be used again after a restart.
        secrets::delete_in(transaction, place.scope, place.name).await?;
        crate::kv::set(
            transaction,
            &notes,
            place.name,
            end.to_rfc3339().into_bytes(),
            None,
        )
        .await
        .context("cannot note that the credential is held in memory")
    }

    pub(crate) fn committed(&self, place: Place<'_>, origin: &str, value: &SecretString) {
        match self.expires_at {
            Some(end) if self.sealing.is_none() => {
                self.store
                    .memory
                    .place(place.scope, place.name, origin, value.clone(), end);
                // The write deleted the sealed row.
                self.store.forget_sealed(place.scope, place.name);
            }
            _ => {
                self.store.memory.unplace(place.scope, place.name);
                self.store
                    .know(place.scope, place.name, value.clone(), self.expires_at);
            }
        }
    }
}

/// Deletes what is at `place` from the database; [`SecretStore::unplace`] forgets the memory.
pub(crate) async fn delete_place(
    transaction: &DatabaseTransaction,
    place: Place<'_>,
) -> anyhow::Result<()> {
    secrets::delete_in(transaction, place.scope, place.name).await?;
    crate::kv::delete(
        transaction,
        &format!("{HELD_SCOPE}{}", place.scope),
        place.name,
    )
    .await
    .context("cannot forget the credential held in memory")?;
    Ok(())
}

/// What is at `place` besides a value: its end, or why there is none. Opens nothing and needs no
/// master key. Without `store`, this process holds nothing in memory.
pub async fn retention(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    place: Place<'_>,
) -> anyhow::Result<Placed<Retention>> {
    if let Some((_, _, end)) =
        store.and_then(|store| store.memory.placed_at(place.scope, place.name))
    {
        return Ok(Placed::Kept(Retention {
            expires_at: Some(end),
            in_memory: true,
        }));
    }
    let sealed = secrets::load_sealed(db, place.scope)
        .await?
        .into_iter()
        .find(|sealed| sealed.name == place.name);
    if let Some(sealed) = sealed {
        return Ok(match sealed.expired() {
            Some(expired) => Placed::Expired(expired.expired_at),
            None => Placed::Kept(Retention {
                expires_at: sealed.expires_at,
                in_memory: false,
            }),
        });
    }
    gone(db, place).await
}

/// The value at `place` for `origin`. An error if it is kept for another origin, or if it is
/// sealed and the master key does not open it.
pub async fn placed(
    db: &DatabaseConnection,
    store: Option<&SecretStore>,
    place: Place<'_>,
    origin: &str,
) -> anyhow::Result<Placed<SecretString>> {
    const OTHER_ORIGIN: &str = "The credentials are for another origin.";
    if let Some((kept_for, value, _)) =
        store.and_then(|store| store.memory.placed_at(place.scope, place.name))
    {
        ensure!(kept_for == origin, OTHER_ORIGIN);
        return Ok(Placed::Kept(value));
    }
    let sealed = secrets::load_sealed(db, place.scope)
        .await?
        .into_iter()
        .find(|sealed| sealed.name == place.name);
    let Some(sealed) = sealed else {
        return gone(db, place).await;
    };
    if let Some(expired) = sealed.expired() {
        return Ok(Placed::Expired(expired.expired_at));
    }
    ensure!(sealed.origin == origin, OTHER_ORIGIN);
    let key = store
        .context("The master key is not configured.")?
        .backends
        .load(db)
        .await?
        .context("The master key is missing.")?;
    Ok(Placed::Kept(sealed.open(&key)?))
}

/// Why `place`, with no row and nothing in memory, has no value.
async fn gone<T>(db: &DatabaseConnection, place: Place<'_>) -> anyhow::Result<Placed<T>> {
    if let Some(expired) = secrets::expired(db, place.scope, place.name).await? {
        return Ok(Placed::Expired(expired.expired_at));
    }
    let note = crate::kv::get(db, &format!("{HELD_SCOPE}{}", place.scope), place.name)
        .await
        .context("cannot read the credential's note")?;
    let Some(note) = note else {
        return Ok(Placed::Absent);
    };
    let end = String::from_utf8(note)
        .ok()
        .and_then(|note| DateTime::parse_from_rfc3339(&note).ok())
        .context("the credential's note has no time")?
        .to_utc();
    Ok(if end <= Utc::now() {
        Placed::Expired(end)
    } else {
        Placed::Lost
    })
}

/// The secrets of this Fronde process: those it holds in memory, and those sealed in its
/// database.
pub struct SecretStore {
    db: DatabaseConnection,
    backends: Backends,
    memory: EphemeralSecrets,
    /// Held by one [`Placing`] at a time, so that the database and the memory agree.
    placing: tokio::sync::Mutex<()>,
    /// The sealed secrets this process knows, by scope and name, for [`SecretStore::values`]:
    /// read by [`SecretStore::read_sealed`], then followed write by write.
    sealed: Mutex<HashMap<(String, String), Known>>,
}

/// A sealed secret's value, and when it ends.
struct Known {
    value: SecretString,
    expires_at: Option<DateTime<Utc>>,
}

impl SecretStore {
    pub fn new(db: DatabaseConnection, backends: Backends) -> Self {
        Self {
            db,
            backends,
            memory: EphemeralSecrets::new(),
            placing: tokio::sync::Mutex::new(()),
            sealed: Mutex::default(),
        }
    }

    fn sealed(&self) -> MutexGuard<'_, HashMap<(String, String), Known>> {
        self.sealed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every value this process holds in memory or knows sealed, of every scope: for what must
    /// keep them out of a log. A sealed secret that another process stores shows at the next
    /// [`SecretStore::read_sealed`].
    pub fn values(&self) -> Vec<SecretString> {
        let now = Utc::now();
        let mut values = self.memory.values();
        values.extend(
            self.sealed()
                .values()
                .filter(|known| known.expires_at.is_none_or(|at| at > now))
                .map(|known| known.value.clone()),
        );
        values
    }

    /// Opens every sealed secret with `key`, once, at start: `None` when there is no master key,
    /// so nothing is sealed. One that expired or does not open is left out. No key is loaded
    /// here, nor later: a keychain would ask to be unlocked.
    pub async fn read_sealed(&self, key: Option<&MasterKey>) -> anyhow::Result<()> {
        let Some(key) = key else {
            return Ok(());
        };
        for row in secrets::load_all(&self.db).await? {
            if let Ok(value) = row.open(key) {
                self.know(&row.scope, &row.name, value, row.expires_at);
            }
        }
        Ok(())
    }

    fn know(
        &self,
        scope: &str,
        name: &str,
        value: SecretString,
        expires_at: Option<DateTime<Utc>>,
    ) {
        let place = (scope.to_owned(), name.to_owned());
        self.sealed().insert(place, Known { value, expires_at });
    }

    fn forget_sealed(&self, scope: &str, name: &str) {
        self.sealed().remove(&(scope.to_owned(), name.to_owned()));
    }

    /// Prepares a write of secrets that live `lifetime` from now, or until removed: more than
    /// [`MAX_IN_MEMORY`], or no end, needs the master key, made now if this is the first.
    pub(crate) async fn placing(&self, lifetime: Option<Duration>) -> anyhow::Result<Placing<'_>> {
        let expires_at = lifetime.map(expiry).transpose()?;
        let order = self.placing.lock().await;
        let sealing = if lifetime.is_some_and(|lifetime| lifetime <= MAX_IN_MEMORY) {
            None
        } else {
            let lock = self.backends.lock().await?;
            let (key, _) = self.backends.load_or_create_locked(&self.db, &lock).await?;
            Some((lock, key))
        };
        Ok(Placing {
            store: self,
            expires_at,
            sealing,
            _order: order,
        })
    }

    pub(crate) fn database(&self) -> &DatabaseConnection {
        &self.db
    }

    /// Forgets what was at `place`, in memory or sealed, once it is removed.
    pub(crate) fn unplace(&self, place: Place<'_>) {
        self.memory.unplace(place.scope, place.name);
        self.forget_sealed(place.scope, place.name);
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
        self.know(SOURCES, name, value.clone(), expires_at);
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
    /// A tool that takes a reference must refuse it in a thread's turn of wake origin
    /// (`Assistant::turn_and_wake`), as a secret card is refused there: that turn follows a
    /// sub-agent's text, not the owner's, and a reference given earlier in the conversation
    /// still works in it.
    pub fn take(&self, reference: &str, scope: &EphemeralScope) -> Result<SecretString, RefError> {
        self.memory.take(reference, scope)
    }

    /// Binds the secret held in memory behind `reference` to `origin` (canonical), the only one
    /// it may be typed on.
    pub fn bind_origin(&self, reference: &str, origin: &str) {
        self.memory.bind_origin(reference, origin);
    }

    /// Reserves the value behind `reference` for `scope`. Once [`ReservedSecret::sent`] says the
    /// value left Fronde, dropping the reservation removes a single-use secret. Before that, or
    /// after [`ReservedSecret::release`], dropping leaves it available.
    pub fn reserve(
        &self,
        reference: &str,
        scope: &EphemeralScope,
    ) -> Result<ReservedSecret<'_>, RefError> {
        let reservation = self.memory.reserve(reference, scope)?;
        Ok(ReservedSecret {
            store: self,
            reference: reference.to_owned(),
            reservation,
            sent: Arc::default(),
        })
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
        let removed = secrets::remove(&self.db, SOURCES, name).await?;
        self.forget_sealed(SOURCES, name);
        Ok(removed)
    }
}

/// The lifetime that `--expires` and the tools' `expires` give: a whole number of hours (`12h`)
/// or days (`30d`), more than 0 and at most [`MAX_LIFETIME`]. A refusal never quotes the text,
/// which may be a secret passed in the wrong place.
pub fn parse_expiry(text: &str) -> anyhow::Result<Duration> {
    const HOUR: u64 = 60 * 60;
    let max_days = MAX_LIFETIME.as_secs() / (24 * HOUR);
    let parsed = text
        .strip_suffix('h')
        .map(|number| (number, HOUR))
        .or_else(|| text.strip_suffix('d').map(|number| (number, 24 * HOUR)))
        // Digits only: `parse` also takes a leading `+`.
        .filter(|(number, _)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
    let Some((number, unit)) = parsed else {
        bail!(
            "--expires takes a whole number of hours or days, such as 12h or 30d; leave it out \
             to keep the secret until it is removed"
        );
    };
    let lifetime = number
        .parse::<u64>()
        .ok()
        .and_then(|number| number.checked_mul(unit))
        .map(Duration::from_secs)
        .filter(|lifetime| *lifetime <= MAX_LIFETIME);
    match lifetime {
        Some(lifetime) if !lifetime.is_zero() => Ok(lifetime),
        Some(_) => bail!(
            "--expires cannot be 0: give at least 1h, or leave it out to keep the secret until it \
             is removed"
        ),
        None => bail!(
            "--expires is too long: give at most {max_days}d, or leave it out to keep the secret \
             until it is removed"
        ),
    }
}

/// An ephemeral secret held while a tool uses it. Dropping it removes a single-use secret when
/// its value was sent, and else leaves it available.
pub struct ReservedSecret<'a> {
    store: &'a SecretStore,
    reference: String,
    reservation: Reservation,
    sent: Arc<AtomicBool>,
}

impl ReservedSecret<'_> {
    pub fn value(&self) -> &SecretString {
        &self.reservation.value
    }

    /// The web origin it may be typed on, if the user was asked for one.
    pub fn origin(&self) -> Option<&str> {
        self.reservation.origin.as_deref()
    }

    /// For the one who sends the value: set it when the value leaves Fronde. A call dropped after
    /// that cannot give a single-use secret a second use.
    pub fn sent(&self) -> Arc<AtomicBool> {
        self.sent.clone()
    }

    /// The target proves it did not use the value: a single-use secret stays.
    pub fn release(self) {
        self.sent.store(false, Ordering::Release);
    }
}

impl Drop for ReservedSecret<'_> {
    fn drop(&mut self) {
        if !self.reservation.once {
            return;
        }
        if self.sent.load(Ordering::Acquire) {
            self.store.memory.consume(&self.reference);
        } else {
            self.store.memory.release(&self.reference);
        }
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
