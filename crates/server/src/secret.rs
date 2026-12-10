//! `fronde secret`: store, list and remove the secrets kept encrypted in `fronde.db`, and rotate
//! or move the master key that seals them.

use anyhow::{Context as _, bail};
use fronde_db::master_key::Backend;
use fronde_db::secret_store::{MAX_LIFETIME, SecretStore};
use fronde_db::secrets;
use fronde_hub::config::Config;
use fronde_hub::origin::Origin;
use secrecy::SecretString;
use std::io::{Read, Write};
use std::time::Duration;
use zeroize::Zeroizing;

/// The value of a secret from `input`, which must not be a terminal: a terminal would echo it.
/// One final line break is dropped.
pub fn read_value(input: impl Read, is_terminal: bool) -> anyhow::Result<SecretString> {
    if is_terminal {
        bail!(
            "standard input is a terminal, which would show the secret as you type it; pass it \
             on standard input instead, from a file (`< file`) or a pipe"
        );
    }
    let limit = secrets::MAX_VALUE_LEN;
    // Room for the longest value and its line break up front: a buffer that grows would leave
    // copies of the secret behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(limit + 3));
    input
        .take((limit + 3) as u64)
        .read_to_end(&mut bytes)
        .context("cannot read the secret from standard input")?;
    let mut value: &[u8] = &bytes;
    if let Some(rest) = value.strip_suffix(b"\n") {
        value = rest.strip_suffix(b"\r").unwrap_or(rest);
    }
    if value.is_empty() {
        bail!("standard input is empty: pass the secret on it");
    }
    if value.len() > limit {
        bail!("the secret is longer than {limit} bytes");
    }
    let text = std::str::from_utf8(value).context("the secret is not UTF-8 text")?;
    let mut owned = String::with_capacity(text.len());
    owned.push_str(text);
    Ok(SecretString::from(owned))
}

/// The lifetime `--expires` gives: a whole number of hours (`12h`) or days (`30d`), more than 0
/// and at most [`MAX_LIFETIME`]. A refusal never quotes the text, which may be a secret passed in
/// the wrong place.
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

/// The database, after moving a master key an earlier version kept in the data directory to
/// where the configuration says.
async fn open(config: &Config) -> anyhow::Result<fronde_db::DatabaseConnection> {
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    fronde_db::master_key::migrate(config.master_key_file()?, &config.data.dir)?;
    fronde_db::open(&config.data.dir).await
}

/// The secret store over the configuration's database and master key.
async fn store(config: &Config) -> anyhow::Result<(SecretStore, fronde_db::DatabaseConnection)> {
    let db = open(config).await?;
    let store = SecretStore::new(db.clone(), config.master_key_backends()?);
    Ok((store, db))
}

/// Store `value` under `name` for `origin`, which is stored canonical, to end `expires` from now,
/// or never. Writes what it did to `out`, with the master key's path when this made it.
pub async fn set(
    config: &Config,
    name: &str,
    origin: &str,
    value: &SecretString,
    expires: Option<Duration>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    secrets::check_name(name)?;
    let origin = match origin.strip_prefix("stdio:") {
        Some(source) if fronde_hub::config::is_valid_name(source) => {
            fronde_hub::stored::stdio_binding(source)
        }
        Some(_) => anyhow::bail!("stdio: must be followed by a valid source name"),
        None => Origin::parse(origin)?.to_string(),
    };
    let (store, db) = store(config).await?;
    crate::warn_if_keychain_off();
    let seal = store.seal(name, &origin, value, expires).await?;
    db.close().await?;
    if seal.key_created {
        let place = config.master_key_backends()?.place_of(&seal.key);
        match seal.key.backend() {
            Backend::File => writeln!(
                out,
                "created the master key {place}: back it up apart from the data directory, \
                 without it the stored secrets are lost"
            )?,
            _ => writeln!(
                out,
                "created the master key in {place}, where it stays: without it the stored \
                 secrets are lost"
            )?,
        }
    }
    match seal.expires_at {
        Some(at) => writeln!(
            out,
            "stored secret {name} for {origin}, expires {}",
            at.format("%Y-%m-%d %H:%M:%S UTC")
        )?,
        None => writeln!(out, "stored secret {name} for {origin}")?,
    }
    Ok(())
}

/// Write each stored secret's name, origin, last change and expiry to `out`, never its value.
pub async fn list(config: &Config, out: &mut impl Write) -> anyhow::Result<()> {
    let (store, db) = store(config).await?;
    let listed = store.list().await?;
    db.close().await?;
    if listed.is_empty() {
        writeln!(out, "no stored secret")?;
    }
    for secret in listed {
        let expiry = match secret.expires_at {
            Some(at) => format!("expires {}", at.format("%Y-%m-%d %H:%M:%S UTC")),
            None => "no expiry".to_owned(),
        };
        writeln!(
            out,
            "{}\t{}\t{}\t{expiry}",
            secret.name,
            secret.origin,
            secret.updated_at.format("%Y-%m-%d %H:%M:%S UTC")
        )?;
    }
    Ok(())
}

/// Remove the secret `name`; an error if there is none.
pub async fn remove(config: &Config, name: &str, out: &mut impl Write) -> anyhow::Result<()> {
    let (store, db) = store(config).await?;
    let removed = store.remove(name).await?;
    db.close().await?;
    if !removed {
        bail!("no stored secret is named {name}; `fronde secret list` shows them");
    }
    writeln!(out, "removed secret {name}")?;
    Ok(())
}

/// Remove a service offline, including credentials that the master key can no longer open.
pub async fn remove_service(config: &Config, name: &str) -> anyhow::Result<()> {
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let _running = fronde_db::running::claim(&config.data.dir, "fronde services remove")?;
    let db = open(config).await?;
    let removed = fronde_db::services::remove(&db, name).await;
    db.close().await?;
    if !removed? {
        bail!("No service is named {name}. Check the service name before retrying.");
    }
    println!("removed service {name}");
    Ok(())
}

/// Replace the master key with a new one and seal every stored secret again with it, in the
/// backend that keeps the key now. Refused while Fronde is running on the same data directory.
pub async fn rotate_key(config: &Config, out: &mut impl Write) -> anyhow::Result<()> {
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let _running = fronde_db::running::claim(&config.data.dir, "fronde secret rotate-key")?;
    let db = open(config).await?;
    crate::warn_if_keychain_off();
    let backends = config.master_key_backends()?;
    let rotated = fronde_db::master_key::rotate(&db, &backends).await;
    db.close().await?;
    let rotated = rotated?;
    writeln!(
        out,
        "rotated the master key {}: {} stored secret(s) sealed again with the new key. Back up \
         the new key apart from the data directory: the old one opens nothing now",
        rotated.place, rotated.secrets
    )?;
    Ok(())
}

/// Keep the master key in the backend named `to` instead: the same key, so every stored secret
/// still opens. Refused while Fronde is running on the same data directory.
pub async fn move_key(config: &Config, to: &str, out: &mut impl Write) -> anyhow::Result<()> {
    let Some(to) = Backend::from_name(to) else {
        bail!("there is no master key backend {to:?}: name file, keychain or systemd");
    };
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let _running = fronde_db::running::claim(&config.data.dir, "fronde secret move-key")?;
    let db = open(config).await?;
    crate::warn_if_keychain_off();
    let backends = config.master_key_backends()?;
    let moved = fronde_db::master_key::move_to(&db, &backends, to).await;
    db.close().await?;
    let moved = moved?;
    writeln!(
        out,
        "moved the master key from {} to {}",
        moved.from_place, moved.to_place
    )?;
    if moved.removed {
        writeln!(out, "removed it from {}", moved.from_place)?;
    } else if moved.from == Backend::Systemd {
        writeln!(
            out,
            "Fronde never removes a systemd credential: remove LoadCredentialEncrypted={}:… \
             from the unit, and the encrypted file it names",
            fronde_db::master_key::CREDENTIAL
        )?;
    }
    Ok(())
}
