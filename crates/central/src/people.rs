//! The people the central signs in: a name and an argon2 hash of their password (ADR 0023).

use anyhow::{Context, bail};
use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use chrono::Utc;
use fronde_entity::central::people;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, QueryOrder, Set};
use zeroize::Zeroizing;

/// The longest name, in characters.
pub const MAX_NAME: usize = 32;

/// The shortest password a person may choose on the central's page, in characters.
pub const MIN_PASSWORD: usize = 10;

/// The longest password accepted, in bytes: argon2 hashes any length, and a longer one only
/// costs the server time.
pub const MAX_PASSWORD: usize = 1024;

/// Refuses a name that is not 1 to [`MAX_NAME`] lowercase ASCII letters, digits or `-`, starting
/// with a letter. Such a name is safe in a cookie, a path and a folder name, and two names that
/// look the same are the same name.
pub fn check_name(name: &str) -> anyhow::Result<()> {
    let valid = name.len() <= MAX_NAME
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !valid {
        bail!(
            "invalid name {name:?}: use 1 to {MAX_NAME} lowercase letters a-z, digits or '-', \
             starting with a letter"
        );
    }
    Ok(())
}

/// Adds the person `name` and returns their new password, which is shown once and stored only
/// as a hash.
pub async fn add(db: &DatabaseConnection, name: &str) -> anyhow::Result<Zeroizing<String>> {
    check_name(name)?;
    if find(db, name).await?.is_some() {
        bail!(
            "{name} already exists; reset their password with `fronde-central person password {name}`"
        );
    }
    let password = random_password()?;
    let row = people::ActiveModel {
        name: Set(name.to_owned()),
        password_hash: Set(hash(&password).await?),
        created_at: Set(Utc::now()),
    };
    row.insert(db).await?;
    Ok(password)
}

/// Gives the person `name` a new random password, returned to be shown once. Every browser of
/// theirs is signed out.
pub async fn reset(db: &DatabaseConnection, name: &str) -> anyhow::Result<Zeroizing<String>> {
    let password = random_password()?;
    set_password(db, name, &password).await?;
    Ok(password)
}

/// Sets the password of the person `name`. Every browser of theirs is signed out, because the
/// sign-in cookie depends on the hash.
pub async fn set_password(
    db: &DatabaseConnection,
    name: &str,
    password: &str,
) -> anyhow::Result<()> {
    let Some(row) = find(db, name).await? else {
        bail!("no person is named {name}; list them with `fronde-central person list`");
    };
    let mut row: people::ActiveModel = row.into();
    row.password_hash = Set(hash(password).await?);
    row.update(db).await?;
    Ok(())
}

/// Removes the person `name`, their nodes and their pairing codes. True when there was one.
pub async fn remove(db: &DatabaseConnection, name: &str) -> anyhow::Result<bool> {
    let removed = people::Entity::delete_by_id(name.to_owned())
        .exec(db)
        .await?;
    Ok(removed.rows_affected > 0)
}

/// Every person's name, in order.
pub async fn list(db: &DatabaseConnection) -> anyhow::Result<Vec<String>> {
    Ok(people::Entity::find()
        .order_by_asc(people::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|person| person.name)
        .collect())
}

/// The person `name`, if there is one.
pub async fn find(db: &DatabaseConnection, name: &str) -> anyhow::Result<Option<people::Model>> {
    Ok(people::Entity::find_by_id(name.to_owned()).one(db).await?)
}

// Match the cost of Argon2::default() so a wrong password takes the same work for any name.
const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// Checks the password off the async workers. An unknown person always fails the check.
pub async fn verify(person: Option<&people::Model>, password: Zeroizing<String>) -> bool {
    let hash = person.map_or_else(
        || DUMMY_HASH.to_owned(),
        |person| person.password_hash.clone(),
    );
    let verified = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false);
    verified && person.is_some()
}

/// The argon2id hash of `password` under a random salt, as a PHC string.
async fn hash(password: &str) -> anyhow::Result<String> {
    if password.len() > MAX_PASSWORD {
        bail!("the password is longer than {MAX_PASSWORD} bytes");
    }
    let password = Zeroizing::new(password.to_owned());
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
            .map_err(|error| anyhow::anyhow!("cannot hash the password: {error}"))
    })
    .await
    .context("the password hash stopped")?
}

/// A random password of 100 bits: four groups of five letters and digits.
fn random_password() -> anyhow::Result<Zeroizing<String>> {
    let text = Zeroizing::new(crate::random_text(20)?.to_ascii_lowercase());
    let mut password = Zeroizing::new(String::with_capacity(23));
    for (index, group) in text.as_bytes().chunks(5).enumerate() {
        if index > 0 {
            password.push('-');
        }
        password.push_str(std::str::from_utf8(group).expect("ASCII"));
    }
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_lowercase_ascii() {
        for name in ["maman", "alix-2", "a"] {
            check_name(name).unwrap();
        }
        for name in [
            "",
            "Maman",
            "2alix",
            "-alix",
            "al ix",
            "alïx",
            "a/b",
            &"a".repeat(MAX_NAME + 1),
        ] {
            assert!(check_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn the_dummy_hash_uses_the_same_cost_as_a_real_hash() {
        let hash = PasswordHash::new(DUMMY_HASH).unwrap();
        assert_eq!(hash.algorithm.as_str(), "argon2id");
        assert_eq!(hash.version, Some(19));
        assert_eq!(
            argon2::Params::try_from(&hash.params).unwrap(),
            argon2::Params::DEFAULT
        );
        assert_eq!(hash.hash.unwrap().len(), argon2::Params::DEFAULT_OUTPUT_LEN);
    }

    #[test]
    fn a_random_password_has_four_groups() {
        let password = random_password().unwrap();
        assert_eq!(password.len(), 23);
        assert_eq!(password.split('-').count(), 4);
        assert_ne!(*password, *random_password().unwrap());
    }
}
