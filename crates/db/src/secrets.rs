//! Secrets the owner stored, each sealed with the master key ([`crate::master_key`]) by
//! XChaCha20-Poly1305 under a random 24-byte nonce. The associated data binds the ciphertext to
//! the row's format version, scope, name and origin, so a row edited or moved to another name,
//! scope or origin fails to open instead of handing its secret to the wrong place.
//!
//! A secret may end: its expiry is a column, bound to the ciphertext like the origin. An expired
//! secret never opens and is not listed. [`purge_expired`] deletes its row and keeps only its
//! name and when it ended, so that a lookup can say that it expired rather than that it never
//! was. Storing or removing the name forgets that note. [`crate::secret_store::SecretStore`] is
//! the store that cards and `fronde secret` use; this module is its sealed backend.
//!
//! The first secret also stores a key check: a fixed text sealed with the same key, in `kv`
//! (`secrets`/`key_check`), under associated data of its own domain (`fronde key check`), so
//! that it can never be taken for a secret row or the other way round. A wrong key is then
//! reported as a wrong key, not as damaged rows, and a new key is never made while it exists.
//! Beside it, `secrets`/`backend` records which backend holds the key
//! ([`crate::master_key::Backends`]), and `secrets`/`keychain_entry` the keychain entry's user
//! for a key in the keychain, written in the same transaction.
//!
//! Origins are stored as the caller gives them: canonical, written by `Origin::to_string()`
//! (`fronde_hub::origin`). Values only leave this module as `SecretString`, and nothing here
//! prints one.

use crate::master_key::{Backend, Backends, MasterKey};
use anyhow::{Context as _, bail};
use chacha20poly1305::aead::{Aead as _, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, SubsecRound as _, Utc};
use fronde_entity::secrets;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect, Set,
};
use secrecy::{ExposeSecret as _, SecretString};
use std::fmt;
use std::sync::Arc;
use zeroize::Zeroizing;

/// The scope of every component credential, for now.
pub const SOURCES: &str = "sources";

/// The sealed format this version writes and reads: the associated data is
/// `fronde secret | version | scope | name | origin`, each part length-prefixed, then the expiry
/// in Unix seconds for a secret that ends.
pub const VERSION: i64 = 1;

const NONCE_LEN: usize = 24;

/// The `kv` scope of the notes that purged secrets of a scope leave, before that scope.
const EXPIRED_SCOPE: &str = "secrets.expired:";

/// Where the key check lives in `kv`.
pub(crate) const CHECK_SCOPE: &str = "secrets";
const CHECK_KEY: &str = "key_check";
/// Where the record of the key's backend lives in `kv`, beside the key check.
const BACKEND_KEY: &str = "backend";
/// Where the record of the keychain entry's user lives in `kv`, for a key in the keychain.
const KEYCHAIN_ENTRY_KEY: &str = "keychain_entry";
/// The key check's format, its first byte; then the nonce, then the sealed text. Format 2 seals
/// it under its own domain label; format 1, written by the first version of the store, sealed it
/// under the secret rows' label: it is still accepted, and sealed again in format 2 by the next
/// write ([`set`], [`upgrade_key_check`]).
const CHECK_VERSION: u8 = 2;
const CHECK_VERSION_ROW_LABEL: u8 = 1;
const CHECK_TEXT: &[u8] = b"fronde key check v1";

/// The domain labels that start the associated data: a secret row, the key check.
const ROW_LABEL: &[u8] = b"fronde secret";
const CHECK_LABEL: &[u8] = b"fronde key check";

/// The longest value accepted, in bytes.
pub const MAX_VALUE_LEN: usize = 64 * 1024;

/// A stored secret as listed: never its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub origin: String,
    pub updated_at: DateTime<Utc>,
    /// When it ends; `None`: it is kept until removed.
    pub expires_at: Option<DateTime<Utc>>,
}

/// A secret that ended: never its value, which does not open any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expired {
    pub name: String,
    pub expired_at: DateTime<Utc>,
}

impl Expired {
    /// What happened and how to fix it, for a secret stored for `binding` (an origin or a
    /// command source).
    pub fn message(&self, binding: &str) -> String {
        let Self { name, expired_at } = self;
        format!(
            "the stored secret {name} expired on {}; store it again with `fronde secret set \
             {name} --origin {binding} --config <your fronde.toml>`, the value on standard input",
            expired_at.format("%Y-%m-%d %H:%M:%S UTC")
        )
    }
}

fn has_expired(expires_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    expires_at.is_some_and(|at| at <= now)
}

/// A stored secret still sealed, as read from the database. [`Sealed::open`] gives its value.
#[derive(Clone)]
pub struct Sealed {
    pub scope: String,
    pub name: String,
    pub origin: String,
    /// When it ends; `None`: it is kept until removed.
    pub expires_at: Option<DateTime<Utc>>,
    version: i64,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

impl fmt::Debug for Sealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealed")
            .field("scope", &self.scope)
            .field("name", &self.name)
            .field("origin", &self.origin)
            .field("expires_at", &self.expires_at)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl From<secrets::Model> for Sealed {
    fn from(row: secrets::Model) -> Self {
        Self {
            scope: row.scope,
            name: row.name,
            origin: row.origin,
            expires_at: row.expires_at,
            version: row.version,
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        }
    }
}

impl Sealed {
    /// When it ended, if it has.
    pub fn expired(&self) -> Option<Expired> {
        self.expires_at
            .filter(|_| has_expired(self.expires_at, Utc::now()))
            .map(|expired_at| Expired {
                name: self.name.clone(),
                expired_at,
            })
    }

    /// The value, if it has not expired and `key` sealed it for this row's version, scope, name,
    /// origin and expiry.
    pub fn open(&self, key: &MasterKey) -> anyhow::Result<SecretString> {
        if let Some(expired) = self.expired() {
            bail!(expired.message(&self.origin));
        }
        let plain = self.plain(&key.cipher())?;
        let text = std::str::from_utf8(&plain)
            .ok()
            .with_context(|| self.damaged())?;
        // Exactly the value's length, so making the `SecretString` does not move it and leave a
        // copy behind.
        let mut value = String::with_capacity(text.len());
        value.push_str(text);
        Ok(SecretString::from(value))
    }

    fn damaged(&self) -> String {
        format!(
            "the stored secret {} cannot be opened: its row was changed or moved; set it again \
             with `fronde secret set {} --origin …`",
            self.name, self.name
        )
    }

    /// The value's bytes, zeroed when dropped, if `cipher`'s key sealed it for this row.
    fn plain(&self, cipher: &XChaCha20Poly1305) -> anyhow::Result<Zeroizing<Vec<u8>>> {
        if self.version != VERSION {
            bail!(
                "the stored secret {} is sealed in format {}, which this Fronde does not read; \
                 run the newer Fronde that stored it, or set it again",
                self.name,
                self.version
            );
        }
        open_with(
            cipher,
            &self.nonce,
            &self.ciphertext,
            &associated_data(
                self.version,
                &self.scope,
                &self.name,
                &self.origin,
                self.expires_at,
            ),
        )
        .with_context(|| self.damaged())
    }
}

/// `fronde secret | version | scope | name | origin`, each part prefixed by its length, then the
/// expiry for a secret that ends. A secret that does not is sealed as before expiries existed.
fn associated_data(
    version: i64,
    scope: &str,
    name: &str,
    origin: &str,
    expires_at: Option<DateTime<Utc>>,
) -> Vec<u8> {
    let mut aad = labelled(ROW_LABEL, version, scope, name, origin);
    if let Some(at) = expires_at {
        push_part(&mut aad, &at.timestamp().to_be_bytes());
    }
    aad
}

/// `label | version | scope | name | origin`, each part prefixed by its length.
fn labelled(label: &[u8], version: i64, scope: &str, name: &str, origin: &str) -> Vec<u8> {
    let version = version.to_be_bytes();
    let parts: [&[u8]; 5] = [
        label,
        &version,
        scope.as_bytes(),
        name.as_bytes(),
        origin.as_bytes(),
    ];
    let mut aad = Vec::new();
    for part in parts {
        push_part(&mut aad, part);
    }
    aad
}

fn push_part(aad: &mut Vec<u8>, part: &[u8]) {
    aad.extend_from_slice(&(part.len() as u32).to_be_bytes());
    aad.extend_from_slice(part);
}

fn new_nonce() -> anyhow::Result<[u8; NONCE_LEN]> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness available: {e}"))?;
    Ok(nonce)
}

fn seal_with(
    cipher: &XChaCha20Poly1305,
    nonce: &[u8; NONCE_LEN],
    plain: &[u8],
    aad: &[u8],
) -> anyhow::Result<Vec<u8>> {
    cipher
        .encrypt(<&XNonce>::from(nonce), Payload { msg: plain, aad })
        .map_err(|_| anyhow::anyhow!("cannot seal the secret"))
}

/// The plain text, zeroed when dropped; an error if anything does not match.
fn open_with(
    cipher: &XChaCha20Poly1305,
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> anyhow::Result<Zeroizing<Vec<u8>>> {
    let nonce: &[u8; NONCE_LEN] = nonce.try_into().context("the nonce has the wrong length")?;
    cipher
        .decrypt(
            <&XNonce>::from(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| anyhow::anyhow!("it does not authenticate"))
}

/// The key check's associated data in `format`.
fn check_aad(format: u8) -> Vec<u8> {
    let label = if format == CHECK_VERSION_ROW_LABEL {
        ROW_LABEL
    } else {
        CHECK_LABEL
    };
    labelled(label, i64::from(format), CHECK_SCOPE, CHECK_KEY, "")
}

/// A new key check for `cipher`'s key, in the current format.
fn seal_check(cipher: &XChaCha20Poly1305) -> anyhow::Result<Vec<u8>> {
    let nonce = new_nonce()?;
    let sealed = seal_with(cipher, &nonce, CHECK_TEXT, &check_aad(CHECK_VERSION))?;
    let mut value = vec![CHECK_VERSION];
    value.extend_from_slice(&nonce);
    value.extend_from_slice(&sealed);
    Ok(value)
}

async fn write_check<C: ConnectionTrait>(db: &C, check: Vec<u8>) -> anyhow::Result<()> {
    crate::kv::set(db, CHECK_SCOPE, CHECK_KEY, check, None)
        .await
        .context("cannot store the master key's check")
}

/// How many rows are stored, expired ones included. It names one column only, so that it also
/// reads a database opened to read only that an older Fronde left without the later ones.
async fn count<C: ConnectionTrait>(db: &C) -> anyhow::Result<u64> {
    secrets::Entity::find()
        .select_only()
        .column(secrets::Column::Name)
        .count(db)
        .await
        .context("cannot read the stored secrets")
}

/// Whether anything is sealed: a secret, or the key check that the first one stored.
pub async fn any_stored<C: ConnectionTrait>(db: &C) -> anyhow::Result<bool> {
    let rows = count(db).await?;
    Ok(rows > 0 || stored_check(db).await?.is_some())
}

/// The backend that holds the master key, as recorded with the first secret; `None` before.
pub async fn recorded_backend<C: ConnectionTrait>(db: &C) -> anyhow::Result<Option<Backend>> {
    crate::kv::get(db, CHECK_SCOPE, BACKEND_KEY)
        .await
        .context("cannot read where the master key is kept")?
        .map(|name| crate::master_key::parse_recorded(&name))
        .transpose()
}

/// The user of the keychain entry that holds the master key, as recorded with the first secret
/// stored under a key from the keychain; `None` before, or for a database from before the record.
pub async fn recorded_keychain_entry<C: ConnectionTrait>(db: &C) -> anyhow::Result<Option<String>> {
    crate::kv::get(db, CHECK_SCOPE, KEYCHAIN_ENTRY_KEY)
        .await
        .context("cannot read where the master key is kept")?
        .map(|user| {
            String::from_utf8(user)
                .context("the database's record of the keychain entry is not text")
        })
        .transpose()
}

/// Record where `key` is kept, its backend and, for the keychain, its entry's user, unless they
/// already are. Called only with a key that opened the key check, or with the first one: the
/// record follows the key.
async fn record_backend<C: ConnectionTrait>(db: &C, key: &MasterKey) -> anyhow::Result<()> {
    let failed = || "cannot record where the master key is kept";
    if recorded_backend(db).await? != Some(key.backend()) {
        crate::kv::set(
            db,
            CHECK_SCOPE,
            BACKEND_KEY,
            key.backend().name().as_bytes().to_vec(),
            None,
        )
        .await
        .context(failed())?;
    }
    let recorded = recorded_keychain_entry(db).await?;
    match key.keychain_entry() {
        Some(entry) if recorded.as_deref() != Some(entry) => {
            crate::kv::set(
                db,
                CHECK_SCOPE,
                KEYCHAIN_ENTRY_KEY,
                entry.as_bytes().to_vec(),
                None,
            )
            .await
            .context(failed())?;
        }
        Some(_) => {}
        None if recorded.is_some() => {
            crate::kv::delete(db, CHECK_SCOPE, KEYCHAIN_ENTRY_KEY)
                .await
                .context(failed())?;
        }
        None => {}
    }
    Ok(())
}

async fn stored_check<C: ConnectionTrait>(db: &C) -> anyhow::Result<Option<Vec<u8>>> {
    crate::kv::get(db, CHECK_SCOPE, CHECK_KEY)
        .await
        .context("cannot read the master key's check in the database")
}

pub(crate) const KEY_RECOVERY: &str = "`fronde secret list` shows only secrets in `sources`. \
                                      Even if the list is empty, service credentials and \
                                      link tokens may remain sealed. See \"Lost keys\" under \
                                      \"Data directory\" in the user guide.";

/// Whether `key` opens the stored key check `check`: an error if not, else whether the check is
/// in the older format and is to be sealed again.
fn opens(key: &MasterKey, check: &[u8]) -> anyhow::Result<bool> {
    let wrong = || {
        format!(
            "this master key (from {}) is not the one that sealed the stored secrets; restore \
             the matching key from a backup. {KEY_RECOVERY}",
            key.backend()
        )
    };
    let (&version, rest) = check.split_first().context("the key check is empty")?;
    if version != CHECK_VERSION && version != CHECK_VERSION_ROW_LABEL {
        bail!("the key check is in format {version}, which this Fronde does not read");
    }
    if rest.len() < NONCE_LEN {
        bail!("the key check is cut short");
    }
    let (nonce, sealed) = rest.split_at(NONCE_LEN);
    let plain = open_with(&key.cipher(), nonce, sealed, &check_aad(version)).with_context(wrong)?;
    if plain.as_slice() != CHECK_TEXT {
        bail!(wrong());
    }
    Ok(version != CHECK_VERSION)
}

/// Check that `key` is the one that sealed the stored secrets. With nothing stored, any key is.
/// Secrets stored without a key check cannot be checked and are refused.
pub async fn check_key<C: ConnectionTrait>(db: &C, key: &MasterKey) -> anyhow::Result<()> {
    let (check, rows) = stored_key_check(db).await?;
    check_recorded(key, check.as_deref(), rows)
}

/// The stored key check, if any, and how many secrets are stored: what [`check_key`] reads.
pub(crate) async fn stored_key_check<C: ConnectionTrait>(
    db: &C,
) -> anyhow::Result<(Option<Vec<u8>>, u64)> {
    let check = stored_check(db).await?;
    Ok((check, count(db).await?))
}

/// [`check_key`] against what [`stored_key_check`] read.
pub(crate) fn check_recorded(
    key: &MasterKey,
    check: Option<&[u8]>,
    rows: u64,
) -> anyhow::Result<()> {
    match check {
        Some(check) => opens(key, check).map(drop),
        None if rows > 0 => bail!(
            "the database holds stored secrets but no key check, so no key can be trusted to \
             open them; restore the data directory from a backup"
        ),
        None => Ok(()),
    }
}

/// Check `key` as [`check_key`] does and, if the key check is in the older format, seal it again
/// in the current one, in one write transaction, which also records the key's backend where it is
/// not recorded yet, or recorded as another. True if the check was sealed again. `fronde serve`
/// calls it at start, so that a database stays in the older format only until then.
pub async fn upgrade_key_check(db: &DatabaseConnection, key: &MasterKey) -> anyhow::Result<bool> {
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    let Some(check) = stored_check(&transaction).await? else {
        return Ok(false);
    };
    let older = opens(key, &check)?;
    if older {
        write_check(&transaction, seal_check(&key.cipher())?).await?;
    }
    // A database from before backends, or keychain entries, were recorded learns where its key is.
    record_backend(&transaction, key).await?;
    transaction
        .commit()
        .await
        .context("cannot store the master key's check")?;
    Ok(older)
}

/// Whether the database has the secrets table. A database last opened by an older Fronde does
/// not, which only [`crate::open_read_only`] sees: [`crate::open`] adds it.
pub async fn table_exists(db: &DatabaseConnection) -> Result<bool, sea_orm::DbErr> {
    fronde_migration::SchemaManager::new(db)
        .has_table("secrets")
        .await
}

/// A secret's name: 1 to 64 ASCII letters, digits, `-`, `_` or `.`.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !ok {
        bail!("secret name {name:?} is not allowed: use 1 to 64 letters, digits, '-', '_' or '.'");
    }
    Ok(())
}

/// Seal `value` with `key` and store it under `scope` and `name`, for `origin` (canonical),
/// replacing any earlier value and its expiry: it is kept until removed. The first secret also stores the key check; later ones are
/// refused if `key` does not open it.
pub async fn set(
    db: &DatabaseConnection,
    key: &MasterKey,
    scope: &str,
    name: &str,
    origin: &str,
    value: &SecretString,
) -> anyhow::Result<()> {
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    set_in(&transaction, key, scope, name, origin, value, None).await?;
    transaction
        .commit()
        .await
        .context("cannot store the secret")
}

pub(crate) async fn set_in(
    transaction: &sea_orm::DatabaseTransaction,
    key: &MasterKey,
    scope: &str,
    name: &str,
    origin: &str,
    value: &SecretString,
    expires_at: Option<DateTime<Utc>>,
) -> anyhow::Result<()> {
    check_name(name)?;
    // Whole seconds: what is sealed is what reads back.
    let expires_at = expires_at.map(|at| at.trunc_subsecs(0));
    let plain = value.expose_secret().as_bytes();
    if plain.is_empty() {
        bail!("the secret {name} is empty");
    }
    if plain.len() > MAX_VALUE_LEN {
        bail!("the secret {name} is longer than {MAX_VALUE_LEN} bytes");
    }
    let cipher = key.cipher();
    let nonce = new_nonce()?;
    let ciphertext = seal_with(
        &cipher,
        &nonce,
        plain,
        &associated_data(VERSION, scope, name, origin, expires_at),
    )?;

    // The real guard against sealing under a key that is not the stored secrets' one: inside the
    // write transaction, so no other writer can store a first secret under another key between
    // this check and this write.
    match stored_check(transaction).await? {
        Some(check) => {
            if opens(key, &check)? {
                write_check(transaction, seal_check(&cipher)?).await?;
            }
        }
        None => {
            check_key(transaction, key).await?;
            write_check(transaction, seal_check(&cipher)?).await?;
        }
    }
    record_backend(transaction, key).await?;
    let now = Utc::now();
    let created_at = secrets::Entity::find_by_id((scope.to_owned(), name.to_owned()))
        .one(transaction)
        .await
        .context("cannot read the stored secrets")?
        .map_or(now, |row| row.created_at);
    let row = secrets::ActiveModel {
        scope: Set(scope.to_owned()),
        name: Set(name.to_owned()),
        origin: Set(origin.to_owned()),
        version: Set(VERSION),
        nonce: Set(nonce.to_vec()),
        ciphertext: Set(ciphertext),
        created_at: Set(created_at),
        updated_at: Set(now),
        expires_at: Set(expires_at),
    };
    secrets::Entity::insert(row)
        .on_conflict(
            sea_orm::sea_query::OnConflict::columns([
                secrets::Column::Scope,
                secrets::Column::Name,
            ])
            .update_columns([
                secrets::Column::Origin,
                secrets::Column::Version,
                secrets::Column::Nonce,
                secrets::Column::Ciphertext,
                secrets::Column::UpdatedAt,
                secrets::Column::ExpiresAt,
            ])
            .to_owned(),
        )
        .exec(transaction)
        .await
        .context("cannot store the secret")?;
    forget_expired(transaction, scope, name).await
}

/// Deletes the secret under `scope` and `name`, and what is noted of its expiry, in the
/// caller's transaction; true if there was one.
pub(crate) async fn delete_in(
    transaction: &sea_orm::DatabaseTransaction,
    scope: &str,
    name: &str,
) -> anyhow::Result<bool> {
    let removed = secrets::Entity::delete_by_id((scope.to_owned(), name.to_owned()))
        .exec(transaction)
        .await
        .context("cannot remove the secret")?
        .rows_affected
        > 0;
    forget_expired(transaction, scope, name).await?;
    clear_key_check_if_empty(transaction).await?;
    Ok(removed)
}

/// Forgets that a secret under `scope` and `name` expired.
async fn forget_expired<C: ConnectionTrait>(db: &C, scope: &str, name: &str) -> anyhow::Result<()> {
    crate::kv::delete(db, &format!("{EXPIRED_SCOPE}{scope}"), name)
        .await
        .context("cannot forget that the secret expired")?;
    Ok(())
}

/// [`set`] with the key from `backends`, made there when nothing is sealed yet
/// ([`Backends::load_or_create`]), all under the backends' [`crate::master_key::KeyLock`]: two
/// first secrets stored at once, from two processes, use one key, and the keychain never ends up
/// holding another key than the one that sealed. Returns the key and whether it was made now.
pub async fn store(
    db: &DatabaseConnection,
    backends: &Backends,
    scope: &str,
    name: &str,
    origin: &str,
    value: &SecretString,
) -> anyhow::Result<(Arc<MasterKey>, bool)> {
    store_expiring(db, backends, scope, name, origin, value, None).await
}

/// [`store`] for a secret that ends at `expires_at`, or never.
pub async fn store_expiring(
    db: &DatabaseConnection,
    backends: &Backends,
    scope: &str,
    name: &str,
    origin: &str,
    value: &SecretString,
    expires_at: Option<DateTime<Utc>>,
) -> anyhow::Result<(Arc<MasterKey>, bool)> {
    let lock = backends.lock().await?;
    let (key, created) = backends.load_or_create_locked(db, &lock).await?;
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    set_in(&transaction, &key, scope, name, origin, value, expires_at).await?;
    transaction
        .commit()
        .await
        .context("cannot store the secret")?;
    drop(lock);
    Ok((key, created))
}

/// Seal every stored secret, of every scope, and the key check again with `new`, each under a
/// fresh nonce, in one write transaction: `old` must open the key check and every row, or nothing
/// changes. The record of the key's backend is left as it is: a rotation keeps the key where it
/// was. Returns how many secrets were sealed again.
pub(crate) async fn reseal(
    db: &DatabaseConnection,
    old: &MasterKey,
    new: &MasterKey,
) -> anyhow::Result<usize> {
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    let Some(check) = stored_check(&transaction).await? else {
        bail!("no secret is stored: there is no master key to rotate yet");
    };
    opens(old, &check)?;
    let (old_cipher, new_cipher) = (old.cipher(), new.cipher());
    let rows = secrets::Entity::find()
        .all(&transaction)
        .await
        .context("cannot read the stored secrets")?;
    let count = rows.len();
    for row in rows {
        let sealed = Sealed::from(row);
        let plain = sealed.plain(&old_cipher)?;
        let nonce = new_nonce()?;
        let ciphertext = seal_with(
            &new_cipher,
            &nonce,
            &plain,
            &associated_data(
                VERSION,
                &sealed.scope,
                &sealed.name,
                &sealed.origin,
                sealed.expires_at,
            ),
        )?;
        secrets::Entity::update(secrets::ActiveModel {
            scope: Set(sealed.scope.clone()),
            name: Set(sealed.name.clone()),
            version: Set(VERSION),
            nonce: Set(nonce.to_vec()),
            ciphertext: Set(ciphertext),
            ..Default::default()
        })
        .exec(&transaction)
        .await
        .with_context(|| format!("cannot seal the stored secret {} again", sealed.name))?;
    }
    write_check(&transaction, seal_check(&new_cipher)?).await?;
    transaction
        .commit()
        .await
        .context("cannot store the secrets sealed with the new key")?;
    Ok(count)
}

/// Remove the secret under `scope` and `name`; true if there was one. Removing the last secret
/// also removes the key check, so that a lost key no longer blocks a new one.
pub async fn remove(db: &DatabaseConnection, scope: &str, name: &str) -> anyhow::Result<bool> {
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    let removed = delete_in(&transaction, scope, name).await?;
    transaction
        .commit()
        .await
        .context("cannot remove the secret")?;
    Ok(removed)
}

pub(crate) async fn clear_key_check_if_empty(
    transaction: &sea_orm::DatabaseTransaction,
) -> anyhow::Result<()> {
    if count(transaction).await? == 0 {
        crate::kv::delete(transaction, CHECK_SCOPE, CHECK_KEY)
            .await
            .context("cannot remove the master key's check")?;
    }
    Ok(())
}

/// The secrets under `scope` that have not expired, by name: names, origins and times, never
/// values.
pub async fn list<C: ConnectionTrait>(db: &C, scope: &str) -> anyhow::Result<Vec<Listed>> {
    let now = Utc::now();
    Ok(rows_of(db, scope)
        .await?
        .into_iter()
        .filter(|row| !has_expired(row.expires_at, now))
        .map(|row| Listed {
            name: row.name,
            origin: row.origin,
            updated_at: row.updated_at,
            expires_at: row.expires_at,
        })
        .collect())
}

async fn rows_of<C: ConnectionTrait>(db: &C, scope: &str) -> anyhow::Result<Vec<secrets::Model>> {
    secrets::Entity::find()
        .filter(secrets::Column::Scope.eq(scope))
        .order_by_asc(secrets::Column::Name)
        .all(db)
        .await
        .context("cannot read the stored secrets")
}

/// Every row of every scope, expired ones included.
pub async fn load_all<C: ConnectionTrait>(db: &C) -> anyhow::Result<Vec<Sealed>> {
    Ok(secrets::Entity::find()
        .all(db)
        .await
        .context("cannot read the stored secrets")?
        .into_iter()
        .map(Sealed::from)
        .collect())
}

/// The secrets under `scope`, still sealed. An expired one that is not purged yet is among them,
/// and does not open.
pub async fn load_sealed<C: ConnectionTrait>(db: &C, scope: &str) -> anyhow::Result<Vec<Sealed>> {
    Ok(rows_of(db, scope)
        .await?
        .into_iter()
        .map(Sealed::from)
        .collect())
}

/// [`load_sealed`] for a database opened to read only, which an older Fronde may have left
/// without the expiry column: nothing there expires.
pub async fn load_sealed_read_only(
    db: &DatabaseConnection,
    scope: &str,
) -> anyhow::Result<Vec<Sealed>> {
    let has_expiry = fronde_migration::SchemaManager::new(db)
        .has_column("secrets", "expires_at")
        .await
        .context("cannot read the stored secrets")?;
    if has_expiry {
        return load_sealed(db, scope).await;
    }
    Ok(secrets::Entity::find()
        .select_only()
        .columns([
            secrets::Column::Scope,
            secrets::Column::Name,
            secrets::Column::Origin,
            secrets::Column::Version,
            secrets::Column::Nonce,
            secrets::Column::Ciphertext,
            secrets::Column::CreatedAt,
            secrets::Column::UpdatedAt,
        ])
        .column_as(
            sea_orm::sea_query::Expr::value(Option::<DateTime<Utc>>::None),
            "expires_at",
        )
        .filter(secrets::Column::Scope.eq(scope))
        .order_by_asc(secrets::Column::Name)
        .into_model::<secrets::Model>()
        .all(db)
        .await
        .context("cannot read the stored secrets")?
        .into_iter()
        .map(Sealed::from)
        .collect())
}

/// The secrets of `scope` that [`purge_expired`] deleted and nothing stored again since. Only
/// reads.
pub async fn purged<C: ConnectionTrait>(db: &C, scope: &str) -> anyhow::Result<Vec<Expired>> {
    let notes = crate::kv::values(db, &format!("{EXPIRED_SCOPE}{scope}"))
        .await
        .context("cannot read the expired secrets")?;
    notes
        .into_iter()
        .map(|note| {
            let note = String::from_utf8(note).context("an expired secret's note is not text")?;
            let (at, name) = note
                .split_once(' ')
                .context("an expired secret's note is cut short")?;
            Ok(Expired {
                name: name.to_owned(),
                expired_at: DateTime::parse_from_rfc3339(at)
                    .context("an expired secret's note has no time")?
                    .to_utc(),
            })
        })
        .collect()
}

/// When the secret `name` of `scope` expired, if it did, purged or not.
pub async fn expired<C: ConnectionTrait>(
    db: &C,
    scope: &str,
    name: &str,
) -> anyhow::Result<Option<Expired>> {
    let row = secrets::Entity::find_by_id((scope.to_owned(), name.to_owned()))
        .one(db)
        .await
        .context("cannot read the stored secrets")?;
    if let Some(row) = row {
        return Ok(Sealed::from(row).expired());
    }
    Ok(purged(db, scope)
        .await?
        .into_iter()
        .find(|expired| expired.name == name))
}

/// Delete every expired secret, of every scope, and note when each ended; returns how many. It
/// writes only when there is one. Needs no master key.
pub async fn purge_expired(db: &DatabaseConnection) -> anyhow::Result<usize> {
    if ending(db).await?.is_empty() {
        return Ok(0);
    }
    let transaction = crate::begin_write(db)
        .await
        .context("cannot write to the database")?;
    // Read again under the write lock: one may have been stored anew meanwhile.
    let ended = ending(&transaction).await?;
    for (scope, name, at) in &ended {
        secrets::Entity::delete_by_id((scope.clone(), name.clone()))
            .exec(&transaction)
            .await
            .context("cannot delete an expired secret")?;
        crate::kv::set(
            &transaction,
            &format!("{EXPIRED_SCOPE}{scope}"),
            name,
            format!("{} {name}", at.to_rfc3339()).into_bytes(),
            None,
        )
        .await
        .context("cannot note that the secret expired")?;
    }
    clear_key_check_if_empty(&transaction).await?;
    transaction
        .commit()
        .await
        .context("cannot delete the expired secrets")?;
    for (_, name, at) in &ended {
        tracing::info!("deleted the stored secret {name}, which expired on {at}");
    }
    Ok(ended.len())
}

/// The scope, name and expiry of every row that has expired.
async fn ending<C: ConnectionTrait>(
    db: &C,
) -> anyhow::Result<Vec<(String, String, DateTime<Utc>)>> {
    let now = Utc::now();
    let rows: Vec<(String, String, Option<DateTime<Utc>>)> = secrets::Entity::find()
        .select_only()
        .columns([
            secrets::Column::Scope,
            secrets::Column::Name,
            secrets::Column::ExpiresAt,
        ])
        .filter(secrets::Column::ExpiresAt.is_not_null())
        .into_tuple()
        .all(db)
        .await
        .context("cannot read the stored secrets")?;
    Ok(rows
        .into_iter()
        .filter_map(|(scope, name, at)| {
            at.filter(|_| has_expired(at, now))
                .map(|at| (scope, name, at))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The version is part of what is authenticated: a row sealed in one format does not open
    /// as another, whatever reads it.
    #[test]
    fn version_is_bound() {
        let key = MasterKey::generate(Backend::File).unwrap();
        let cipher = key.cipher();
        let nonce = new_nonce().unwrap();
        let sealed = seal_with(
            &cipher,
            &nonce,
            b"value",
            &associated_data(1, "sources", "caldav", "https://cloud.example", None),
        )
        .unwrap();
        let opened = open_with(
            &cipher,
            &nonce,
            &sealed,
            &associated_data(1, "sources", "caldav", "https://cloud.example", None),
        )
        .unwrap();
        assert_eq!(opened.as_slice(), b"value");
        assert!(
            open_with(
                &cipher,
                &nonce,
                &sealed,
                &associated_data(2, "sources", "caldav", "https://cloud.example", None),
            )
            .is_err()
        );
    }

    /// The key check and the secret rows are sealed under different domain labels: a check does
    /// not open as a row with the same scope, name and origin, nor the other way round.
    #[test]
    fn key_check_has_its_own_domain() {
        let key = MasterKey::generate(Backend::File).unwrap();
        let check = seal_check(&key.cipher()).unwrap();
        assert_eq!(check[0], CHECK_VERSION);
        assert!(
            !opens(&key, &check).unwrap(),
            "a current check needs no new seal"
        );
        let (nonce, sealed) = check[1..].split_at(NONCE_LEN);
        let as_row = associated_data(i64::from(CHECK_VERSION), CHECK_SCOPE, CHECK_KEY, "", None);
        assert!(open_with(&key.cipher(), nonce, sealed, &as_row).is_err());
        assert_ne!(check_aad(CHECK_VERSION), as_row);
    }

    /// A key check written by the first version of the store, under the rows' label.
    fn row_labelled_check(key: &MasterKey) -> Vec<u8> {
        let nonce = new_nonce().unwrap();
        let aad = associated_data(1, CHECK_SCOPE, CHECK_KEY, "", None);
        let sealed = seal_with(&key.cipher(), &nonce, CHECK_TEXT, &aad).unwrap();
        let mut check = vec![CHECK_VERSION_ROW_LABEL];
        check.extend_from_slice(&nonce);
        check.extend_from_slice(&sealed);
        check
    }

    /// A check in the older format still opens with its key, and is sealed again in the current
    /// format by the next write, in the same transaction, or by `upgrade_key_check`; a wrong key
    /// is still refused.
    #[tokio::test]
    async fn older_key_check_is_accepted_and_sealed_again() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open(dir.path()).await.unwrap();
        let key = MasterKey::generate(Backend::File).unwrap();
        let other = MasterKey::generate(Backend::File).unwrap();
        let old = row_labelled_check(&key);
        assert!(
            opens(&key, &old).unwrap(),
            "the older format is to be sealed again"
        );
        assert!(opens(&other, &old).is_err());

        // Through `set`.
        write_check(&db, old.clone()).await.unwrap();
        check_key(&db, &key).await.unwrap();
        assert!(check_key(&db, &other).await.is_err());
        let value = SecretString::from("value");
        assert!(
            set(&db, &other, SOURCES, "a", "https://x", &value)
                .await
                .is_err()
        );
        assert_eq!(
            stored_check(&db).await.unwrap().unwrap(),
            old,
            "refused, unchanged"
        );
        set(&db, &key, SOURCES, "a", "https://x", &value)
            .await
            .unwrap();
        let new = stored_check(&db).await.unwrap().unwrap();
        assert_eq!(new[0], CHECK_VERSION);
        assert!(!opens(&key, &new).unwrap());

        // Through `upgrade_key_check`, which `serve` runs at start.
        write_check(&db, old.clone()).await.unwrap();
        assert!(upgrade_key_check(&db, &other).await.is_err());
        assert_eq!(stored_check(&db).await.unwrap().unwrap(), old);
        assert!(upgrade_key_check(&db, &key).await.unwrap());
        let new = stored_check(&db).await.unwrap().unwrap();
        assert_eq!(new[0], CHECK_VERSION);
        assert!(!upgrade_key_check(&db, &key).await.unwrap(), "only once");
        assert_eq!(stored_check(&db).await.unwrap().unwrap(), new);
    }

    /// Length prefixes keep parts apart: moving a character from one part to the next changes
    /// the associated data.
    #[test]
    fn parts_do_not_run_together() {
        assert_ne!(
            associated_data(1, "sources", "a", "bhttps://x", None),
            associated_data(1, "sources", "ab", "https://x", None)
        );
    }
}
