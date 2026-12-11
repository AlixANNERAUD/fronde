//! Changes `fronde.toml`, keeping everything the file holds: comments, order, formatting. It adds
//! a `[[sources]]` entry once an admin answered a setup card, and adds or removes an
//! `[accounts]` entry from the settings page. Only Fronde's own process calls it.
//!
//! The file is replaced atomically (`fronde-fs`), keeps its mode (never wider), and is never
//! written through a link; a hard link to it is detached by the rename. An entry never holds a
//! secret: its credentials name stored ones.

use anyhow::{Context, bail};
use fronde_hub::config::{
    Account, AccountForm, ComponentConfig, Config, INHERITED_SIGN_IN, LEGACY_ACCOUNT,
    LEGACY_PROVIDER, PROVIDERS, Secret, SourceConfig,
};
use std::path::Path;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value, value};

/// The line written above an entry Fronde adds.
const ADDED: &str = "# Added by Fronde from a setup card in the chat.";
/// The line written above an account the settings page adds.
const ADDED_ACCOUNT: &str = "# Added by Fronde from the settings page.";

/// A secret as an entry names it: `{ stored = "…" }`, or a file or variable, never a value.
fn secret(secret: &Secret) -> InlineTable {
    let mut table = InlineTable::new();
    match secret {
        Secret::Stored { stored } => table.insert("stored", stored.as_str().into()),
        Secret::File { file } => table.insert("file", file.display().to_string().into()),
        Secret::Env { env } => table.insert("env", env.as_str().into()),
    };
    table
}

/// `entry` as a `[[sources]]` table.
fn table(entry: &ComponentConfig) -> anyhow::Result<Table> {
    let mut table = Table::new();
    table["kind"] = value("component");
    table["name"] = value(entry.name.as_str());
    let path = entry
        .path
        .to_str()
        .with_context(|| format!("{} is not UTF-8", entry.path.display()))?;
    table["path"] = value(path);
    if !entry.allow.is_empty() {
        let mut allow = Array::new();
        for a in &entry.allow {
            if a.local {
                let mut local = InlineTable::new();
                local.insert("origin", a.origin.to_string().into());
                local.insert("local", true.into());
                allow.push(Value::InlineTable(local));
            } else {
                allow.push(a.origin.to_string());
            }
        }
        table["allow"] = value(allow);
    }
    if !entry.settings.is_empty() {
        let mut settings = Table::new();
        for (key, setting) in &entry.settings {
            settings[key.as_str()] = value(setting.as_str());
        }
        table["settings"] = Item::Table(settings);
    }
    if !entry.credentials.is_empty() {
        let mut credentials = ArrayOfTables::new();
        for c in &entry.credentials {
            let mut credential = Table::new();
            credential["origin"] = value(c.origin.to_string());
            if let Some(basic) = &c.basic {
                let mut inline = InlineTable::new();
                inline.insert("username", basic.username.as_str().into());
                inline.insert("password", Value::InlineTable(secret(&basic.password)));
                credential["basic"] = value(inline);
            }
            if let Some(bearer) = &c.bearer {
                credential["bearer"] = value(secret(bearer));
            }
            credentials.push(credential);
        }
        table["credentials"] = Item::ArrayOfTables(credentials);
    }
    table.decor_mut().set_prefix(format!("\n{ADDED}\n"));
    Ok(table)
}

/// `entry` as the text to paste at the end of `fronde.toml`.
pub fn snippet(entry: &ComponentConfig) -> anyhow::Result<String> {
    let mut document = DocumentMut::new();
    let mut sources = ArrayOfTables::new();
    sources.push(table(entry)?);
    document["sources"] = Item::ArrayOfTables(sources);
    Ok(document.to_string().trim_start().to_owned())
}

/// The text of `fronde.toml`, `text`, with `entry` added as its last `[[sources]]` entry: the
/// rest kept as written. Whether the result still loads is for [`add_component`] to check.
pub fn with_entry(text: &str, entry: &ComponentConfig) -> anyhow::Result<String> {
    let mut document: DocumentMut = text.parse().context("cannot read it as TOML")?;
    let sources = document
        .entry("sources")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    let Some(sources) = sources.as_array_of_tables_mut() else {
        bail!("its sources are not written as [[sources]] tables");
    };
    sources.push(table(entry)?);
    Ok(document.to_string())
}

/// How the file is replaced: [`fronde_fs::write_atomic_mode`], unless a test makes it fail.
pub type Write = fn(&Path, &str, u32) -> std::io::Result<()>;

/// Replaces `path` with `text`, mode `mode`, atomically.
pub fn write_atomic(path: &Path, text: &str, mode: u32) -> std::io::Result<()> {
    fronde_fs::write_atomic_mode(path, text, mode)
}

/// Why an entry was not added to the file.
#[derive(Debug)]
pub enum NotAdded {
    /// The file cannot be written as it is (a read-only mount, a link, a file that does not
    /// read): the owner pastes the entry by hand.
    Unwritable(anyhow::Error),
    /// Adding it would leave a configuration Fronde cannot start with (a source of that name
    /// added by hand meanwhile, a check of `config::load` that fails), or the file kept changing:
    /// nothing is written, and pasting the entry would not do either. `error` never quotes the
    /// file, which may hold a secret written in plain. `sources` are the file's entries, when it
    /// could be read.
    Refused {
        error: anyhow::Error,
        sources: Option<Vec<SourceConfig>>,
    },
}

/// What identifies the file's content as read: replaced or edited, it changes. An edit in
/// place that keeps the size, within the granularity of the file system's timestamps, keeps
/// it too: that one goes unnoticed.
#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    modified: Option<std::time::SystemTime>,
    len: u64,
}

/// The file at `path` as it is now, refused for a link or anything but a file, and its mode.
fn stamp(path: &Path) -> anyhow::Result<(Stamp, u32)> {
    let metadata = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot read {}", path.display()))?;
    if metadata.file_type().is_symlink() {
        bail!(
            "{} is a link: Fronde does not replace it with a file",
            path.display()
        );
    }
    if !metadata.is_file() {
        bail!("{} is not a file", path.display());
    }
    #[cfg(unix)]
    let (dev, ino, mode) = {
        use std::os::unix::fs::MetadataExt as _;
        (metadata.dev(), metadata.ino(), metadata.mode() & 0o777)
    };
    #[cfg(not(unix))]
    let mode = 0o600;
    Ok((
        Stamp {
            #[cfg(unix)]
            dev,
            #[cfg(unix)]
            ino,
            modified: metadata.modified().ok(),
            len: metadata.len(),
        },
        mode,
    ))
}

/// A refusal for a text of `path` that `config::load` would refuse: logged with the path and,
/// for TOML that does not parse, the line, never the error itself, which quotes the file;
/// `with_entry` when only the text with the new entry fails.
fn not_loading(
    path: &Path,
    text: &str,
    error: &anyhow::Error,
    with_entry: bool,
    sources: Option<Vec<SourceConfig>>,
) -> NotAdded {
    let line = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<toml::de::Error>())
        .and_then(toml::de::Error::span)
        .map(|span| text[..span.start.min(text.len())].matches('\n').count() + 1);
    let at = line
        .map(|line| format!(" at line {line}"))
        .unwrap_or_default();
    let what = if with_entry {
        "would no longer load with the new entry"
    } else {
        "no longer loads"
    };
    tracing::warn!(
        "{}{at} {what}: nothing was written; `fronde check` says why",
        path.display()
    );
    let message = if with_entry {
        format!(
            "with the new entry, {} would no longer load; nothing was written; the owner can run `fronde check`",
            path.display()
        )
    } else {
        format!(
            "{} no longer loads; nothing was written; the owner can run `fronde check`",
            path.display()
        )
    };
    NotAdded::Refused {
        error: anyhow::anyhow!(message),
        sources,
    }
}

/// `fronde.toml` read and checked for `entry`, not written yet.
struct Checked {
    before: Stamp,
    mode: u32,
    /// The text with the entry.
    new: String,
    /// The file's entries, as it is.
    current: Vec<SourceConfig>,
    /// The file's entries, with the new one.
    added: Vec<SourceConfig>,
}

/// Reads `path` and checks that `entry` can be added to it: no entry of that name, and the
/// file, as it is and with the entry, passes every check of `config::load`.
fn read_checked(path: &Path, base: &Path, entry: &ComponentConfig) -> Result<Checked, NotAdded> {
    let unwritable = |error: anyhow::Error| NotAdded::Unwritable(error);
    let (before, mode) = stamp(path).map_err(unwritable)?;
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read {}", path.display()))
        .map_err(unwritable)?;
    let current = fronde_hub::config::load_str(&text, base)
        .map_err(|error| not_loading(path, &text, &error, false, None))?
        .sources;
    if current.iter().any(|s| s.name() == entry.name) {
        return Err(NotAdded::Refused {
            error: anyhow::anyhow!(
                "{} already has a [[sources]] entry named {}, added since Fronde started; nothing was written",
                path.display(),
                entry.name
            ),
            sources: Some(current),
        });
    }
    let new = with_entry(&text, entry)
        .with_context(|| format!("{}", path.display()))
        .map_err(unwritable)?;
    let added = fronde_hub::config::load_str(&new, base)
        .map_err(|error| not_loading(path, &new, &error, true, Some(current.clone())))?
        .sources;
    Ok(Checked {
        before,
        mode,
        new,
        current,
        added,
    })
}

/// Whether `entry` could be added to the configuration file `path` now, as [`add_component`]
/// would check it, without writing anything: the file's entries, when it reads.
pub fn check_component(
    path: &Path,
    base: &Path,
    entry: &ComponentConfig,
) -> Result<Vec<SourceConfig>, NotAdded> {
    read_checked(path, base, entry).map(|checked| checked.current)
}

/// Adds `entry` to the configuration file `path`, whose relative paths are read from `base`,
/// and returns the file's `[[sources]]` entries with it.
///
/// The file is read again: an entry of the same name added by hand since Fronde started is
/// refused, and the new text must pass every check `config::load` makes, so that Fronde still
/// starts. The file is replaced atomically by a rename, keeping its mode: a hard link to it
/// keeps the old content, detached. Just before the rename, the file's inode, modification time
/// and size are compared with those read: a change (an edit meanwhile) reads it again, once,
/// then refuses. An edit in the instant between that check and the rename is lost, and so is
/// one that keeps the size within the granularity of the file system's timestamps.
pub fn add_component(
    path: &Path,
    base: &Path,
    entry: &ComponentConfig,
    write: Write,
) -> Result<Vec<SourceConfig>, NotAdded> {
    for _ in 0..2 {
        let checked = read_checked(path, base, entry)?;
        let (now, _) = stamp(path).map_err(NotAdded::Unwritable)?;
        if now != checked.before {
            continue;
        }
        write(path, &checked.new, checked.mode)
            .with_context(|| format!("cannot write {}", path.display()))
            .map_err(NotAdded::Unwritable)?;
        return Ok(checked.added);
    }
    Err(NotAdded::Refused {
        error: anyhow::anyhow!(
            "{} kept changing while Fronde added the entry; nothing was written",
            path.display()
        ),
        sources: None,
    })
}

/// Why a change of `[accounts]` from the settings page was not made.
#[derive(Debug)]
pub enum AccountEdit {
    /// The request does not fit the file. The message says how to fix it, in French for the
    /// page.
    Refused(String),
    /// The file cannot be read or written.
    Failed(anyhow::Error),
}

fn refused(message: impl Into<String>) -> AccountEdit {
    AccountEdit::Refused(message.into())
}

/// Reads `path`, applies `change` to its text, checks that the result loads, and replaces the
/// file as [`add_component`] does. The refusals never quote the file, which may hold a secret
/// written in plain.
fn edit_accounts<T>(
    path: &Path,
    base: &Path,
    write: Write,
    change: impl Fn(&mut DocumentMut, &Config) -> Result<T, AccountEdit>,
) -> Result<T, AccountEdit> {
    for _ in 0..2 {
        let (before, mode) = stamp(path).map_err(AccountEdit::Failed)?;
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))
            .map_err(AccountEdit::Failed)?;
        let unloadable = || {
            refused(
                "fronde.toml ne se charge pas : lance `fronde check`, corrige-le, puis réessaie.",
            )
        };
        let current = fronde_hub::config::load_str(&text, base).map_err(|_| unloadable())?;
        let mut document: DocumentMut = text.parse().map_err(|_| unloadable())?;
        let result = change(&mut document, &current)?;
        let new = document.to_string();
        let next = fronde_hub::config::load_str(&new, base).map_err(|_| {
            refused(
                "Avec ce changement, fronde.toml ne se chargerait plus : lance `fronde check` et \
                 fais le changement à la main.",
            )
        })?;
        next.check_inherited().map_err(|_| {
            refused(format!(
                "Fronde reçoit {INHERITED_SIGN_IN} dans son environnement : un compte Claude doit \
                 nommer cette variable. Garde ce compte ou retire la variable."
            ))
        })?;
        let (now, _) = stamp(path).map_err(AccountEdit::Failed)?;
        if now != before {
            continue;
        }
        write(path, &new, mode)
            .with_context(|| format!("cannot write {}", path.display()))
            .map_err(AccountEdit::Failed)?;
        return Ok(result);
    }
    Err(refused(
        "fronde.toml a changé pendant l'écriture : réessaie.",
    ))
}

/// The `[accounts]` table of `document`, made when there is none.
fn accounts_table(document: &mut DocumentMut) -> Result<&mut Table, AccountEdit> {
    let accounts = document.entry("accounts").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    accounts.as_table_mut().ok_or_else(|| {
        refused("Écris les comptes de fronde.toml en sections [accounts.<nom>], puis réessaie.")
    })
}

/// Declares the account the legacy form stands for, so that adding another one keeps it. An
/// account without a token never signed in, and is left out.
fn declare_legacy(document: &mut DocumentMut, current: &Config) -> Result<(), AccountEdit> {
    let Some(legacy) = current.accounts().into_iter().next() else {
        return Ok(());
    };
    // The key goes with its comments.
    let token = match legacy.form {
        AccountForm::AgentToken => document
            .get_mut("agent")
            .and_then(Item::as_table_mut)
            .and_then(|agent| agent.remove_entry("oauth_token")),
        AccountForm::Inherited => {
            let mut table = InlineTable::new();
            table.insert("env", INHERITED_SIGN_IN.into());
            Some(("oauth_token".into(), value(table)))
        }
        AccountForm::Declared | AccountForm::Unsigned => None,
    };
    let Some((key, token)) = token else {
        return Ok(());
    };
    let mut entry = Table::new();
    entry["provider"] = value(LEGACY_PROVIDER);
    entry.insert_formatted(&key, token);
    entry.decor_mut().set_prefix(format!("\n{ADDED_ACCOUNT}\n"));
    accounts_table(document)?.insert(LEGACY_ACCOUNT, Item::Table(entry));
    Ok(())
}

/// Adds `[accounts.<name>]` on `provider` to `path`. A Claude account reads the secret stored
/// under its name. The provider's account that was its only one stays its default.
pub fn add_account(
    path: &Path,
    base: &Path,
    name: &str,
    provider: &str,
    write: Write,
) -> Result<(), AccountEdit> {
    if !fronde_hub::config::is_valid_name(name) {
        return Err(refused(
            "Le nom d'un compte commence par une lettre minuscule, puis a des lettres, des \
             chiffres ou des _, 64 au plus.",
        ));
    }
    if !PROVIDERS.contains(&provider) {
        return Err(refused(
            "Choisis un fournisseur : claude, codex, agy ou opencode.",
        ));
    }
    edit_accounts(path, base, write, |document, current| {
        let legacy = current.accounts.is_empty();
        let existing = current.accounts();
        if existing
            .iter()
            .any(|a| a.name == name && !(legacy && a.form == AccountForm::Unsigned))
        {
            return Err(refused(format!(
                "Le compte « {name} » existe déjà : choisis un autre nom."
            )));
        }
        if legacy {
            declare_legacy(document, current)?;
        }
        let accounts = accounts_table(document)?;
        let same: Vec<String> = existing
            .iter()
            .filter(|a| a.provider == provider && accounts.contains_key(&a.name))
            .map(|a| a.name.clone())
            .collect();
        // With two accounts on a provider, the file must say which one is the default.
        if let [only] = same.as_slice()
            && let Some(table) = accounts.get_mut(only).and_then(Item::as_table_like_mut)
        {
            table.insert("default", value(true));
        }
        let mut entry = Table::new();
        entry["provider"] = value(provider);
        if provider == LEGACY_PROVIDER {
            let mut token = InlineTable::new();
            token.insert("stored", name.into());
            entry["oauth_token"] = value(token);
        }
        entry.decor_mut().set_prefix(format!("\n{ADDED_ACCOUNT}\n"));
        accounts.insert(name, Item::Table(entry));
        Ok(())
    })
}

/// Connects the model provider `id` to the OpenCode account `name` in `path`: with the API key
/// stored under `stored`, or with OpenCode's sign-in when `None`. Connecting it again the same
/// way changes nothing.
pub fn connect_model_provider(
    path: &Path,
    base: &Path,
    name: &str,
    id: &str,
    stored: Option<&str>,
    write: Write,
) -> Result<(), AccountEdit> {
    if !fronde_hub::opencode::is_model_provider(id) {
        return Err(refused(
            "L'identifiant d'un fournisseur de modèles est celui d'OpenCode, comme openrouter.",
        ));
    }
    if stored.is_none() && fronde_hub::opencode::sign_in(id).is_none() {
        return Err(refused(
            "OpenCode n'a pas de connexion pour ce fournisseur : saisis une clé d'API.",
        ));
    }
    edit_accounts(path, base, write, |document, current| {
        let Some(account) = current.accounts.get(name) else {
            return Err(refused(format!(
                "Aucun compte « {name} » dans fronde.toml."
            )));
        };
        if account.provider != fronde_hub::opencode::PROVIDER {
            return Err(refused(
                "Seul un compte OpenCode a des fournisseurs de modèles.",
            ));
        }
        let key = account.api_keys.get(id);
        let signs_in = account.sign_in.iter().any(|known| known == id);
        match (stored, key) {
            (Some(stored), Some(Secret::Stored { stored: known })) if stored == known => {
                return Ok(());
            }
            (_, Some(Secret::File { .. } | Secret::Env { .. })) => {
                return Err(refused(format!(
                    "La clé de {id} vient d'un fichier ou d'une variable : change-la là."
                )));
            }
            (_, Some(Secret::Stored { .. })) => {
                return Err(refused(format!(
                    "{id} a déjà une clé sous un autre nom : retire-la de fronde.toml d'abord."
                )));
            }
            (None, None) if signs_in => return Ok(()),
            (Some(_), None) if signs_in => {
                return Err(refused(format!(
                    "{id} se connecte déjà avec OpenCode : retire-le de sign_in dans \
                     fronde.toml d'abord."
                )));
            }
            _ => {}
        }
        let entry = accounts_table(document)?
            .get_mut(name)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| refused("Écris ce compte en section [accounts.<nom>]."))?;
        let unexpected = || refused("fronde.toml écrit ce compte d'une forme inattendue.");
        match stored {
            Some(stored) => {
                let keys = entry
                    .entry("api_keys")
                    .or_insert_with(|| value(InlineTable::new()))
                    .as_table_like_mut()
                    .ok_or_else(unexpected)?;
                let secret = secret(&Secret::Stored {
                    stored: stored.to_owned(),
                });
                keys.insert(id, value(secret));
            }
            None => entry
                .entry("sign_in")
                .or_insert_with(|| value(Array::new()))
                .as_array_mut()
                .ok_or_else(unexpected)?
                .push(id),
        }
        Ok(())
    })
}

/// Sets the model of the OpenCode account `name`'s threads that name none, in `path`; `None`
/// removes it.
pub fn set_account_model(
    path: &Path,
    base: &Path,
    name: &str,
    model: Option<&str>,
    write: Write,
) -> Result<(), AccountEdit> {
    edit_accounts(path, base, write, |document, current| {
        let Some(account) = current.accounts.get(name) else {
            return Err(refused(format!(
                "Aucun compte « {name} » dans fronde.toml."
            )));
        };
        if account.provider != fronde_hub::opencode::PROVIDER {
            return Err(refused("Seul un compte OpenCode a un modèle par défaut."));
        }
        if let Some(model) = model {
            let Some(id) = fronde_hub::opencode::model_provider(model) else {
                return Err(refused(
                    "Écris le modèle comme OpenCode le nomme, fournisseur/modèle, par exemple \
                     openrouter/anthropic/claude-sonnet-4.5.",
                ));
            };
            if !account.api_keys.contains_key(id) && !account.sign_in.iter().any(|i| i == id) {
                return Err(refused(format!(
                    "Le compte ne connecte pas {id} : ajoute ce fournisseur d'abord."
                )));
            }
        }
        let entry = accounts_table(document)?
            .get_mut(name)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| refused("Écris ce compte en section [accounts.<nom>]."))?;
        match model {
            Some(model) => {
                entry.insert("model", value(model));
            }
            None => {
                entry.remove("model");
            }
        }
        Ok(())
    })
}

/// Removes the account `name` from `path`, and returns it.
pub fn remove_account(
    path: &Path,
    base: &Path,
    name: &str,
    write: Write,
) -> Result<Account, AccountEdit> {
    edit_accounts(path, base, write, |document, current| {
        let existing = current.accounts();
        let Some(account) = existing.iter().find(|a| a.name == name) else {
            return Err(refused(format!(
                "Aucun compte « {name} » dans fronde.toml."
            )));
        };
        if existing.len() == 1 {
            return Err(refused(
                "C'est le seul compte : ajoute-en un autre avant de le retirer.",
            ));
        }
        let others = existing
            .iter()
            .filter(|a| a.provider == account.provider && a.name != name)
            .count();
        if account.default && others > 1 {
            return Err(refused(format!(
                "« {name} » est le compte par défaut de {} : mets d'abord `default = true` sur un \
                 autre compte dans fronde.toml.",
                account.provider
            )));
        }
        accounts_table(document)?.remove(name);
        Ok(account.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fronde_hub::config::{Allow, BasicCredential, CredentialConfig};
    use fronde_hub::origin::Origin;

    fn entry() -> ComponentConfig {
        let origin = Origin::parse("https://cloud.example").unwrap();
        ComponentConfig {
            name: "calendar".into(),
            path: "/app/components/calendar.wasm".into(),
            manifest: None,
            sha256: None,
            manifest_sha256: None,
            allow: vec![
                Allow {
                    origin: origin.clone(),
                    local: false,
                },
                Allow {
                    origin: Origin::parse("http://192.168.1.10:5232").unwrap(),
                    local: true,
                },
            ],
            settings: [(
                "events_url".to_owned(),
                "https://cloud.example/dav/".to_owned(),
            )]
            .into(),
            credentials: vec![CredentialConfig {
                origin,
                basic: Some(BasicCredential {
                    username: "alix".into(),
                    password: Secret::Stored {
                        stored: "calendar_caldav".into(),
                    },
                }),
                bearer: None,
            }],
        }
    }

    /// A model provider joins an OpenCode account with its stored key or its sign-in, once, and
    /// a key the owner manages stays theirs.
    #[test]
    fn connects_a_model_provider_to_an_opencode_account() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("fronde.toml");
        let base = format!(
            "[server]\ntoken = {{ env = \"HUB\" }}\n[data]\ndir = {:?}\n\
             timezone = \"Europe/Paris\"\n\
             [accounts.work]\nprovider = \"opencode\" # kept\n\
             [accounts.work.api_keys]\nmistral = {{ env = \"MY_KEY\" }}\n",
            directory.path().join("data").display().to_string()
        );
        std::fs::write(&path, &base).unwrap();
        let connect = |id: &str, stored: Option<&str>| {
            connect_model_provider(&path, directory.path(), "work", id, stored, write_atomic)
        };
        connect("openrouter", Some("opencode_work_openrouter")).unwrap();
        connect("openrouter", Some("opencode_work_openrouter")).unwrap();
        connect("github-copilot", None).unwrap();
        connect("github-copilot", None).unwrap();
        let config = fronde_hub::config::load(&path).unwrap();
        let account = &config.accounts["work"];
        assert_eq!(account.sign_in, ["github-copilot"]);
        assert_eq!(account.api_keys.len(), 2);
        assert!(std::fs::read_to_string(&path).unwrap().contains("# kept"));
        let model = |model: Option<&str>| {
            set_account_model(&path, directory.path(), "work", model, write_atomic)
        };
        model(Some("openrouter/anthropic/claude-sonnet-4.5")).unwrap();
        let config = fronde_hub::config::load(&path).unwrap();
        assert_eq!(
            config.accounts["work"].model.as_deref(),
            Some("openrouter/anthropic/claude-sonnet-4.5")
        );
        for refused in ["gpt-5", "anthropic/claude-sonnet-4.5"] {
            let error = model(Some(refused)).unwrap_err();
            assert!(
                matches!(error, AccountEdit::Refused(_)),
                "{refused}: {error:?}"
            );
        }
        model(None).unwrap();
        let config = fronde_hub::config::load(&path).unwrap();
        assert_eq!(config.accounts["work"].model, None);
        for (id, stored) in [
            ("mistral", Some("opencode_work_mistral")),
            ("github-copilot", Some("copilot")),
            ("openrouter", Some("another")),
            ("anthropic", None),
            ("Open Router", Some("x")),
        ] {
            let refused = connect(id, stored).unwrap_err();
            assert!(
                matches!(refused, AccountEdit::Refused(_)),
                "{id}: {refused:?}"
            );
        }
    }

    #[test]
    fn the_snippet_names_the_stored_secret() {
        let snippet = snippet(&entry()).unwrap();
        assert_eq!(
            snippet,
            "# Added by Fronde from a setup card in the chat.\n\
             [[sources]]\n\
             kind = \"component\"\n\
             name = \"calendar\"\n\
             path = \"/app/components/calendar.wasm\"\n\
             allow = [\"https://cloud.example\", { origin = \"http://192.168.1.10:5232\", local = true }]\n\
             \n\
             [sources.settings]\n\
             events_url = \"https://cloud.example/dav/\"\n\
             \n\
             [[sources.credentials]]\n\
             origin = \"https://cloud.example\"\n\
             basic = { username = \"alix\", password = { stored = \"calendar_caldav\" } }\n"
        );
    }

    const CONFIG: &str = "# Mine.\n[server]\ntoken = { env = \"UNUSED\" }\n[data]\ndir = \"data\"\ntimezone = \"Europe/Paris\"\n[memory]\ngit = false\n";

    fn never(_: &Path, _: &str, _: u32) -> std::io::Result<()> {
        panic!("nothing is written")
    }

    /// `fronde.toml` holding `text` in a new directory.
    fn file(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fronde.toml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn the_entry_is_added_and_the_file_still_loads() {
        let (dir, path) = file(CONFIG);
        let sources = add_component(&path, dir.path(), &entry(), write_atomic).unwrap();
        assert_eq!(sources.len(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(CONFIG), "{text}");
        assert_eq!(
            fronde_hub::config::load(&path).unwrap().sources[0].name(),
            "calendar"
        );
    }

    #[test]
    fn a_name_the_file_has_already_is_refused() {
        let by_hand = format!(
            "{CONFIG}[[sources]]\nkind = \"mcp\"\nname = \"calendar\"\nurl = \"https://mcp.example\"\n"
        );
        let (dir, path) = file(&by_hand);
        let Err(NotAdded::Refused { error, sources }) =
            add_component(&path, dir.path(), &entry(), never)
        else {
            panic!("refused");
        };
        assert!(
            format!("{error:#}").contains("already has a [[sources]] entry named calendar"),
            "{error:#}"
        );
        assert_eq!(sources.unwrap()[0].name(), "calendar");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), by_hand);
    }

    #[test]
    fn an_entry_load_would_refuse_is_not_written() {
        let (dir, path) = file(CONFIG);
        let mut reserved = entry();
        reserved.name = "fronde".into();
        let Err(NotAdded::Refused { error, .. }) =
            add_component(&path, dir.path(), &reserved, never)
        else {
            panic!("refused");
        };
        assert!(
            format!("{error:#}").contains("would no longer load"),
            "{error:#}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), CONFIG);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_never_written_through() {
        let (dir, path) = file(CONFIG);
        let link = dir.path().join("link.toml");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let Err(NotAdded::Unwritable(error)) = add_component(&link, dir.path(), &entry(), never)
        else {
            panic!("unwritable");
        };
        assert!(format!("{error:#}").contains("is a link"), "{error:#}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), CONFIG);
    }

    #[test]
    fn an_inline_sources_array_is_left_alone() {
        let text = "sources = []\n";
        let error = with_entry(text, &entry()).unwrap_err();
        assert!(format!("{error:#}").contains("[[sources]]"), "{error:#}");
    }

    fn loaded(path: &Path, dir: &Path) -> fronde_hub::config::Config {
        let text = std::fs::read_to_string(path).unwrap();
        fronde_hub::config::load_str(&text, dir).unwrap()
    }

    /// Adding an account to the legacy form declares the account it had, so that it stays.
    #[test]
    fn the_legacy_account_is_declared_before_another_is_added() {
        let text = format!("{CONFIG}[agent]\n# The token.\noauth_token = {{ env = \"TOKEN\" }}\n");
        let (dir, path) = file(&text);
        add_account(&path, dir.path(), "work", "codex", write_atomic).unwrap();
        let new = std::fs::read_to_string(&path).unwrap();
        assert!(
            new.contains("# Mine.") && new.contains("# The token."),
            "{new}"
        );
        let config = loaded(&path, dir.path());
        assert!(config.agent.oauth_token.is_none(), "{new}");
        assert_eq!(config.accounts.len(), 2, "{new}");
        assert!(
            matches!(&config.accounts["claude"].oauth_token, Some(Secret::Env { env }) if env == "TOKEN"),
            "{new}"
        );
    }

    /// An account without a token never signed in: a Claude account may take its name.
    #[test]
    fn an_unsigned_legacy_account_is_replaced() {
        let (dir, path) = file(CONFIG);
        add_account(&path, dir.path(), "claude", "claude", write_atomic).unwrap();
        let config = loaded(&path, dir.path());
        assert_eq!(config.accounts.len(), 1);
        assert!(
            matches!(&config.accounts["claude"].oauth_token, Some(Secret::Stored { stored }) if stored == "claude")
        );
    }

    /// Fronde never picks which subscription pays: a default with two other accounts stays.
    #[test]
    fn the_default_of_several_accounts_is_not_removed() {
        let text = format!(
            "{CONFIG}[accounts.a]\nprovider = \"codex\"\ndefault = true\n\
             [accounts.b]\nprovider = \"codex\"\n[accounts.c]\nprovider = \"codex\"\n"
        );
        let (dir, path) = file(&text);
        let Err(AccountEdit::Refused(reason)) = remove_account(&path, dir.path(), "a", never)
        else {
            panic!("not refused");
        };
        assert!(reason.contains("default = true"), "{reason}");
        remove_account(&path, dir.path(), "b", write_atomic).unwrap();
        assert_eq!(loaded(&path, dir.path()).accounts.len(), 2);
    }
}
