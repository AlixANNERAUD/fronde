//! The settings page (`/auth/settings`): the subscription accounts, the scheduled tasks and the
//! web password. Every route needs the web sign-in, and every change the page's own origin
//! (`web::router`). Refusals are French, for the page, and no answer holds a secret.

use crate::config_edit::{self, AccountEdit};
use crate::peers::Machines;
use crate::web::{Checked, Web};
use anyhow::Context as _;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use chrono::{DateTime, Utc};
use fronde_agent::provider::Provider;
use fronde_agent::sign_in::{Challenge, Login, LoginBusy, LoginFailure, SignIn as _};
use fronde_agent::threads::OnRejection;
use fronde_db::secrets;
use fronde_hub::config::{Account, Config, Secret, ThreadsConfig};
use fronde_hub::routines;
use fronde_hub::schedules::{self, ScheduleChange};
use fronde_hub::threads::{AccountWindow, ThreadControl as _};
use secrecy::SecretString;
use secrecy::zeroize::Zeroizing;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

/// The longest password the page sets, in bytes.
const MAX_PASSWORD: usize = 1024;
/// The longest authorization code or token the page sends, in bytes.
const MAX_PASTED: usize = 8 * 1024;

/// What the settings routes need besides [`Web`], one per server.
pub(crate) struct Settings {
    /// The configuration Fronde started with.
    config: Config,
    /// `server.token`, which the web password must differ from.
    token: SecretString,
    logins: crate::codex::Logins,
    /// One change of `fronde.toml`, of the password file or of a stored token at a time.
    writes: tokio::sync::Mutex<()>,
    /// The latest sign-in started from the page, per account.
    sign_ins: Mutex<HashMap<String, Attempt>>,
}

/// A sign-in started from the page.
struct Attempt {
    shown: Arc<Mutex<SignInView>>,
    /// Takes the authorization code, for a provider that asks for one.
    code: Option<oneshot::Sender<SecretString>>,
    task: JoinHandle<()>,
}

/// What the page shows of a sign-in: the page to open, and the code to type there.
#[derive(Clone, Serialize)]
struct SignInView {
    state: SignInState,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    /// The provider gives a code to paste back in the page.
    paste: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'static str>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum SignInState {
    Starting,
    Waiting,
    Done,
    Failed,
}

impl SignInState {
    fn running(self) -> bool {
        matches!(self, Self::Starting | Self::Waiting)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Settings {
    pub(crate) fn new(config: Config, token: SecretString) -> Self {
        let logins = crate::codex::Logins {
            data: config.data.dir.clone(),
            path: crate::agent_path(&config),
            env: crate::codex::login_environment(&config),
            opencode: crate::codex::Logins::opencode_accounts(&config),
        };
        Self {
            config,
            token,
            logins,
            writes: Default::default(),
            sign_ins: Default::default(),
        }
    }

    /// The configuration as the file holds it now: accounts added or removed since Fronde
    /// started included. The one it started with when the file does not load.
    fn current(&self) -> (Config, Option<&'static str>) {
        let Some(path) = self.config.path() else {
            return (self.config.clone(), None);
        };
        match fronde_hub::config::load(path) {
            Ok(config) => (config, None),
            Err(_) => (
                self.config.clone(),
                Some("fronde.toml ne se charge pas : lance `fronde check`."),
            ),
        }
    }

    /// The file account changes are written to, and the directory its paths are relative to.
    fn file(&self) -> Result<(&std::path::Path, &std::path::Path), Failure> {
        self.config
            .path()
            .and_then(|path| Some((path, path.parent()?)))
            .ok_or_else(|| refused("Fronde n'a pas été lancé avec un fichier de configuration."))
    }

    fn account(&self, name: &str) -> Result<Account, Failure> {
        self.current()
            .0
            .accounts()
            .into_iter()
            .find(|account| account.name == name)
            .ok_or_else(|| {
                Failure::Refused(StatusCode::NOT_FOUND, "Ce compte n'existe pas.".into())
            })
    }

    /// Stops the sign-in of `account`, and the program it runs.
    fn stop(&self, account: &str) {
        if let Some(attempt) = lock(&self.sign_ins).remove(account) {
            attempt.task.abort();
        }
    }
}

/// Why a request was not done.
enum Failure {
    /// With what the person can do about it.
    Refused(StatusCode, String),
    /// Something broke; the details go to the log only.
    Internal(anyhow::Error),
}

fn refused(message: impl Into<String>) -> Failure {
    Failure::Refused(StatusCode::BAD_REQUEST, message.into())
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl From<AccountEdit> for Failure {
    fn from(edit: AccountEdit) -> Self {
        match edit {
            AccountEdit::Refused(message) => refused(message),
            AccountEdit::Failed(error) => {
                tracing::error!("cannot change the configuration file: {error:#}");
                refused(
                    "Fronde ne peut pas écrire fronde.toml : vérifie ses droits, ou fais le \
                     changement à la main.",
                )
            }
        }
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Refused(status, message) => (status, message),
            Self::Internal(error) => {
                tracing::error!("a settings request failed: {error:#}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Impossible pour le moment ; le journal du serveur dit pourquoi.".into(),
                )
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

/// The body as JSON. The refusal never quotes it: it may hold a secret.
fn body<T: DeserializeOwned>(bytes: &Bytes) -> Result<T, Failure> {
    serde_json::from_slice(bytes).map_err(|_| refused("Requête invalide."))
}

pub(crate) fn routes() -> Router<Arc<Web>> {
    Router::new()
        .route("/auth/settings", get(show))
        .route("/auth/settings/accounts", post(add_account))
        .route("/auth/settings/accounts/{name}", delete(remove_account))
        .route(
            "/auth/settings/accounts/{name}/sign-in",
            post(start_sign_in).delete(stop_sign_in),
        )
        .route("/auth/settings/accounts/{name}/model", post(set_model))
        .route(
            "/auth/settings/accounts/{name}/providers/{id}/key",
            post(set_key),
        )
        .route(
            "/auth/settings/accounts/{name}/providers/{id}/sign-in",
            post(start_provider_sign_in),
        )
        .route("/auth/settings/accounts/{name}/code", post(send_code))
        .route("/auth/settings/accounts/{name}/token", post(set_token))
        .route(
            "/auth/settings/schedules/{id}",
            post(change_schedule).delete(remove_schedule),
        )
        .route(
            "/auth/settings/routines/preview",
            post(preview_routine).layer(axum::extract::DefaultBodyLimit::max(256 * 1024)),
        )
        .route("/auth/settings/delegated-work", post(change_delegated_work))
        .route("/auth/settings/password", post(change_password))
}

#[derive(Serialize)]
struct View {
    accounts: Vec<AccountView>,
    /// Why the accounts shown are those Fronde started with.
    #[serde(skip_serializing_if = "Option::is_none")]
    accounts_error: Option<&'static str>,
    /// The file's accounts are not those the node runs with.
    restart_needed: bool,
    schedules: Vec<ScheduleView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routines: Option<Vec<routines::Revision>>,
    /// Absent outside a personal node, null if the stored preference could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    on_rejection: Option<Option<OnRejection>>,
    /// The node's rule, not the owner's override or a prediction of which models can run.
    #[serde(skip_serializing_if = "Option::is_none")]
    review_policy: Option<ReviewPolicy>,
    /// Exact matches only, not a route or an account's current capabilities.
    #[serde(skip_serializing_if = "Option::is_none")]
    delegated_models: Option<BTreeSet<DelegatedModel>>,
    password: PasswordView,
}

#[derive(Serialize)]
struct AccountView {
    name: String,
    provider: String,
    default: bool,
    signed_in: bool,
    /// How it signs in: `device` or `paste` from the page, a `token` stored from the page, or a
    /// token from a `file` or a variable (`env`) that the owner manages; `opencode` for the
    /// model providers of an OpenCode account.
    method: &'static str,
    /// An OpenCode account's model providers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    model_providers: Vec<ModelProviderView>,
    /// An OpenCode account's model for its threads that name none.
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    windows: Vec<AccountWindow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in: Option<SignInView>,
}

#[derive(Serialize)]
struct ModelProviderView {
    id: String,
    /// As `AccountView::method`: a key stored from the page (`token`), a `file` or an `env`
    /// variable, or OpenCode's own sign-in (`device`).
    method: &'static str,
    connected: bool,
}

#[derive(Serialize)]
struct ScheduleView {
    id: i64,
    title: String,
    rule: String,
    provider: String,
    account: Option<String>,
    enabled: bool,
    next_run: Option<DateTime<Utc>>,
    last_run: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct PasswordView {
    change: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

/// The file `[web] password` names, which the page may replace; else why it may not.
fn password_file(web: &Web) -> Result<PathBuf, &'static str> {
    if web.sign_in.is_none() {
        return Err("Cette page n'a pas de mot de passe ([web] auth = \"none\", ou centrale).");
    }
    match web
        .settings
        .config
        .web
        .as_ref()
        .and_then(|web| web.password.as_ref())
    {
        Some(Secret::File { file }) => Ok(file.clone()),
        _ => Err(
            "Le mot de passe vient d'une variable d'environnement : change-la, puis redémarre Fronde.",
        ),
    }
}

async fn show(State(web): State<Arc<Web>>) -> Result<Response, Failure> {
    let settings = &web.settings;
    let (config, accounts_error) = settings.current();
    let stored = secrets::list(&web.database, secrets::SOURCES).await?;
    let claude = crate::claude_origin()?;
    let mut windows: HashMap<String, Vec<AccountWindow>> =
        crate::thread_control::ThreadBridge(web.threads.clone())
            .accounts()
            .into_iter()
            .map(|account| (account.name, account.windows))
            .collect();
    let data = &settings.config.data.dir;
    let accounts = config.accounts();
    let shown = accounts
        .iter()
        .map(|account| {
            let name = &account.name;
            let model_providers = if account.provider == Provider::OPENCODE.id {
                model_providers(account, data, &stored)
            } else {
                Vec::new()
            };
            let (method, signed_in) = match account.provider.as_str() {
                id if id == Provider::OPENCODE.id => (
                    "opencode",
                    !model_providers.is_empty()
                        && model_providers.iter().all(|provider| provider.connected),
                ),
                id if id == Provider::CODEX.id => (
                    "device",
                    crate::codex::signed_in(&crate::codex::home(data, name)),
                ),
                id if id == Provider::AGY.id => (
                    "paste",
                    crate::antigravity::signed_in(&crate::antigravity::home(data, name)),
                ),
                _ => match &account.token {
                    Some(Secret::Stored { stored: secret }) => (
                        "token",
                        stored
                            .iter()
                            .any(|listed| listed.name == *secret && listed.origin == claude),
                    ),
                    Some(token @ Secret::File { .. }) => ("file", token.resolve().is_ok()),
                    Some(token @ Secret::Env { .. }) => ("env", token.resolve().is_ok()),
                    None => ("none", false),
                },
            };
            AccountView {
                name: name.clone(),
                provider: account.provider.clone(),
                default: account.default,
                signed_in,
                method,
                model_providers,
                model: account.model.clone(),
                windows: windows.remove(name).unwrap_or_default(),
                sign_in: lock(&settings.sign_ins)
                    .get(name)
                    .map(|attempt| lock(&attempt.shown).clone()),
            }
        })
        .collect();
    // What a running node read of each account: a change needs a restart.
    let declared = |accounts: Vec<Account>| -> HashSet<Declared> {
        accounts
            .into_iter()
            .map(|a| {
                let mut model_providers: Vec<String> =
                    a.api_keys.into_keys().chain(a.sign_in).collect();
                model_providers.sort();
                (a.name, a.provider, a.default, model_providers, a.model)
            })
            .collect()
    };
    let restart_needed = declared(accounts) != declared(settings.config.accounts());
    let schedules = schedules::list(&web.database)
        .await?
        .into_iter()
        .map(|row| ScheduleView {
            id: row.id,
            title: row.title,
            // A stored rule that this version cannot read is still shown, and can be removed.
            rule: schedules::Rule::parse(&row.rule)
                .map_or_else(|_| row.rule.clone(), |rule| rule.french()),
            provider: row.provider,
            account: row.account,
            enabled: row.enabled,
            next_run: row.enabled.then_some(row.next_run),
            last_run: row.last_run,
        })
        .collect();
    let password = match password_file(&web) {
        Ok(_) => PasswordView {
            change: true,
            reason: None,
        },
        Err(reason) => PasswordView {
            change: false,
            reason: Some(reason),
        },
    };
    let on_rejection = if personal_node(&web) {
        Some(
            OnRejection::read(&web.database, &web.owner)
                .await
                .inspect_err(|error| {
                    tracing::error!("cannot read the review preference: {error:#}");
                })
                .ok(),
        )
    } else {
        None
    };
    let view = View {
        accounts: shown,
        accounts_error,
        restart_needed,
        schedules,
        routines: private_routines(&web).await?,
        on_rejection,
        review_policy: on_rejection
            .flatten()
            .map(|_| review_policy(&settings.config.threads)),
        delegated_models: if matches!(on_rejection, Some(Some(_)))
            && settings.config.threads.max_depth > 0
            && !restart_needed
            && accounts_error.is_none()
        {
            Some(delegated_models(&web).await)
        } else {
            None
        },
        password,
    };
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(view)).into_response())
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum ReviewPolicy {
    DelegationDisabled,
    ReviewDisabled,
    NoAuthorChoices,
    NoReviewerChoices,
    RetriesDisabled,
    Threshold { rejections_per_step: u8 },
}

fn review_policy(threads: &ThreadsConfig) -> ReviewPolicy {
    let team = &threads.team;
    if threads.max_depth == 0 {
        ReviewPolicy::DelegationDisabled
    } else if !team.cross_review {
        ReviewPolicy::ReviewDisabled
    } else if team
        .mechanical
        .iter()
        .chain(&team.implement)
        .all(Vec::is_empty)
    {
        ReviewPolicy::NoAuthorChoices
    } else if team.review.iter().all(Vec::is_empty) {
        ReviewPolicy::NoReviewerChoices
    } else if !team.escalate {
        ReviewPolicy::RetriesDisabled
    } else {
        ReviewPolicy::Threshold {
            rejections_per_step: team.review_rejections.get(),
        }
    }
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct DelegatedModel {
    role: &'static str,
    provider: &'static str,
    model: String,
}

/// Intersect the running policy (not pending file edits) with each provider's last catalog.
/// Never expose ladder order, account names, descriptions or unobserved fallback rules.
async fn delegated_models(web: &Web) -> BTreeSet<DelegatedModel> {
    let team = &web.settings.config.threads.team;
    let mut matches = BTreeSet::new();
    for provider in web.threads.providers() {
        if !Provider::named(provider).is_some_and(|p| p.background_turns)
            || web.threads.account_on(provider, None).is_none()
        {
            continue;
        }
        let Ok(models) = web.threads.models(provider).await else {
            continue;
        };
        let observed: HashSet<_> = models.into_iter().map(|model| model.id).collect();
        for (role, ladder) in [
            ("lookup", &team.lookup),
            ("mechanical", &team.mechanical),
            ("implement", &team.implement),
            ("hard", &team.hard),
            ("review", &team.review),
        ] {
            for choice in ladder.iter().flatten() {
                let id = &choice.model;
                if choice.provider == provider
                    && observed.contains(id)
                    && id.len() <= 256
                    && !id
                        .chars()
                        .any(|c| c.is_whitespace() || fronde_protocol::text::hidden(c))
                {
                    matches.insert(DelegatedModel {
                        role,
                        provider,
                        model: id.clone(),
                    });
                }
            }
        }
    }
    matches
}

fn personal_node(web: &Web) -> bool {
    !web.relayed && web.sign_in.is_some() && routines::enabled(&web.settings.config)
}

async fn change_delegated_work(
    State(web): State<Arc<Web>>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    if !personal_node(&web) {
        return Err(personal_node_required());
    }
    // Only a single string field. A derived enum would accept {"stop": null} too.
    let fields: HashMap<String, String> = body(&bytes)?;
    let choice = match (fields.len(), fields.get("on_rejection").map(String::as_str)) {
        (1, Some("node")) => OnRejection::Node,
        (1, Some("stop")) => OnRejection::Stop,
        _ => return Err(refused("Requête invalide.")),
    };
    let _writing = web.settings.writes.lock().await;
    choice.save(&web.database, &web.owner).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn private_routines(web: &Web) -> Result<Option<Vec<routines::Revision>>, Failure> {
    if !personal_node(web) {
        return Ok(None);
    }
    Ok(Some(routines::list(&web.database, &web.owner).await?))
}

fn personal_node_required() -> Failure {
    Failure::Refused(
        StatusCode::FORBIDDEN,
        "Nœud personnel authentifié requis.".into(),
    )
}

async fn preview_routine(State(web): State<Arc<Web>>, bytes: Bytes) -> Result<Response, Failure> {
    let versions = private_routines(&web)
        .await?
        .ok_or_else(personal_node_required)?;
    let inputs: routines::Inputs = body(&bytes)?;
    if !inputs.valid() {
        return Err(refused("Vérifie les références des deux listes."));
    }
    let report = inputs.preview(&versions).ok_or_else(|| {
        Failure::Refused(
            StatusCode::NOT_FOUND,
            "Version de routine introuvable.".into(),
        )
    })?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(report)).into_response())
}

/// An account's name, provider, default flag, model providers and model.
type Declared = (String, String, bool, Vec<String>, Option<String>);

/// What each model provider of the OpenCode account `account` signs in with, and whether it
/// can.
fn model_providers(
    account: &Account,
    data: &std::path::Path,
    stored: &[secrets::Listed],
) -> Vec<ModelProviderView> {
    let origin = fronde_hub::origin::Origin::parse(fronde_hub::opencode::ORIGIN)
        .map(|origin| origin.to_string());
    let keys = account.api_keys.iter().map(|(id, key)| {
        let (method, connected) = match key {
            Secret::Stored { stored: name } => (
                "token",
                stored.iter().any(|listed| {
                    listed.name == *name && origin.as_ref().is_ok_and(|o| listed.origin == *o)
                }),
            ),
            key @ Secret::File { .. } => ("file", key.resolve().is_ok()),
            key @ Secret::Env { .. } => ("env", key.resolve().is_ok()),
        };
        ModelProviderView {
            id: id.clone(),
            method,
            connected,
        }
    });
    let signed = crate::opencode::signed_in(data, &account.name);
    let sign_ins = account.sign_in.iter().map(|id| ModelProviderView {
        id: id.clone(),
        method: "device",
        connected: signed.contains(id),
    });
    keys.chain(sign_ins).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewAccount {
    provider: String,
    name: String,
}

async fn add_account(State(web): State<Arc<Web>>, bytes: Bytes) -> Result<StatusCode, Failure> {
    let new: NewAccount = body(&bytes)?;
    let settings = &web.settings;
    let _writes = settings.writes.lock().await;
    let (path, base) = settings.file()?;
    // A Claude account reads the secret stored under its name: one stored for another use would
    // never open for it.
    if new.provider == Provider::CLAUDE.id {
        let claude = crate::claude_origin()?;
        let taken = secrets::list(&web.database, secrets::SOURCES)
            .await?
            .into_iter()
            .any(|secret| secret.name == new.name && secret.origin != claude);
        if taken {
            return Err(refused(format!(
                "Un secret nommé « {} » sert déjà à autre chose : choisis un autre nom.",
                new.name
            )));
        }
    }
    config_edit::add_account(
        path,
        base,
        &new.name,
        &new.provider,
        config_edit::write_atomic,
    )?;
    tracing::info!("the settings page added the account {}", new.name);
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_account(
    State(web): State<Arc<Web>>,
    Path(name): Path<String>,
) -> Result<StatusCode, Failure> {
    let settings = &web.settings;
    let _writes = settings.writes.lock().await;
    let (path, base) = settings.file()?;
    let removed = config_edit::remove_account(path, base, &name, config_edit::write_atomic)?;
    settings.stop(&name);
    tracing::info!("the settings page removed the account {name}");
    forget_sign_in(&web, &removed).await.map_err(|error| {
        tracing::error!("cannot delete the sign-in of the removed account {name}: {error:#}");
        refused(
            "Le compte est retiré, mais sa connexion n'a pas pu être effacée : le journal du \
             serveur dit pourquoi.",
        )
    })?;
    Ok(StatusCode::NO_CONTENT)
}

/// Deletes the sign-in of an account that left the file: Codex's and Antigravity's credential
/// file, OpenCode's sign-ins, and each stored token or API key that no other account reads. A
/// token in a file or a variable is the owner's.
async fn forget_sign_in(web: &Web, account: &Account) -> anyhow::Result<()> {
    let data = &web.settings.config.data.dir;
    if account.provider == Provider::OPENCODE.id {
        crate::opencode::forget_sign_ins(data, &account.name)?;
        let origin = fronde_hub::origin::Origin::parse(fronde_hub::opencode::ORIGIN)?.to_string();
        for key in account.api_keys.values() {
            forget_stored(web, key, &origin).await?;
        }
        return Ok(());
    }
    let credential = match account.provider.as_str() {
        id if id == Provider::CODEX.id => {
            // Only through real directories: the account's agents write its home, and could
            // replace it with a link to elsewhere.
            let home = crate::codex::home(data, &account.name);
            let credential = home.join("auth.json");
            let real = |path: &std::path::Path, directory: bool| {
                std::fs::symlink_metadata(path).is_ok_and(|entry| {
                    if directory {
                        entry.is_dir()
                    } else {
                        entry.is_file()
                    }
                })
            };
            let directories = [
                data.join("accounts"),
                data.join("accounts").join(&account.name),
                home,
            ];
            (directories.iter().all(|path| real(path, true)) && real(&credential, false))
                .then_some(credential)
        }
        id if id == Provider::AGY.id => {
            // Only through real directories: the account's agents write its home.
            let home = crate::antigravity::home(data, &account.name);
            crate::antigravity::signed_in(&home).then(|| crate::antigravity::credential_file(&home))
        }
        _ => None,
    };
    if let Some(credential) = credential {
        match std::fs::remove_file(&credential) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("cannot delete {}", credential.display()));
            }
        }
        return Ok(());
    }
    match &account.token {
        Some(token) => forget_stored(web, token, &crate::claude_origin()?).await,
        None => Ok(()),
    }
}

/// Removes the secret `secret` names, stored for `origin`, unless another account reads it.
async fn forget_stored(web: &Web, secret: &Secret, origin: &str) -> anyhow::Result<()> {
    let Secret::Stored { stored } = secret else {
        return Ok(());
    };
    let shared = web.settings.current().0.accounts().iter().any(|other| {
        other
            .token
            .iter()
            .chain(other.api_keys.values())
            .any(|secret| matches!(secret, Secret::Stored { stored: name } if name == stored))
    });
    let listed = secrets::list(&web.database, secrets::SOURCES).await?;
    if !shared
        && listed
            .iter()
            .any(|s| s.name == *stored && s.origin == origin)
    {
        web.secrets.remove(stored).await?;
    }
    Ok(())
}

/// Starts what `fronde account login` runs, and shows its page and code in the settings page.
async fn start_sign_in(
    State(web): State<Arc<Web>>,
    Path(name): Path<String>,
) -> Result<StatusCode, Failure> {
    let settings = &web.settings;
    let account = settings.account(&name)?;
    let provider = Provider::ALL
        .into_iter()
        .find(|p| p.id == account.provider && p.id != Provider::CLAUDE.id)
        .ok_or_else(|| refused("Un compte Claude se connecte avec son jeton."))?;
    if provider.id == Provider::OPENCODE.id {
        return Err(refused(
            "Un compte OpenCode connecte chacun de ses fournisseurs de modèles à part.",
        ));
    }
    begin_sign_in(settings, name.clone(), provider, || {
        settings.logins.login(provider, &name)
    })
}

/// Adds OpenCode's sign-in of a model provider to the account, if it is not there yet, and
/// starts it.
async fn start_provider_sign_in(
    State(web): State<Arc<Web>>,
    Path((name, id)): Path<(String, String)>,
) -> Result<StatusCode, Failure> {
    let settings = &web.settings;
    {
        let _writes = settings.writes.lock().await;
        let (path, base) = settings.file()?;
        config_edit::connect_model_provider(
            path,
            base,
            &name,
            &id,
            None,
            config_edit::write_atomic,
        )?;
    }
    begin_sign_in(settings, name.clone(), &Provider::OPENCODE, || {
        let logins = &settings.logins;
        crate::opencode::device_login(
            &logins.data,
            &name,
            &id,
            logins.path.as_deref(),
            &logins.env,
        )
        .map(Login::Device)
    })
}

/// Runs `login` of the account `name` unless one of it runs already, and shows it in the page.
fn begin_sign_in(
    settings: &Settings,
    name: String,
    provider: &'static Provider,
    login: impl FnOnce() -> anyhow::Result<Login>,
) -> Result<StatusCode, Failure> {
    let mut sign_ins = lock(&settings.sign_ins);
    if sign_ins
        .get(&name)
        .is_some_and(|attempt| lock(&attempt.shown).state.running())
    {
        return Ok(StatusCode::NO_CONTENT);
    }
    let login = login().map_err(|error| {
        if error.is::<LoginBusy>() {
            refused("Une autre connexion de ce compte est en cours : termine-la, puis réessaie.")
        } else {
            tracing::warn!("cannot start the sign-in of the account {name}: {error:#}");
            refused(format!(
                "Impossible de lancer la connexion : vérifie que le programme de {} est installé \
                 (`mise run agent`), le journal du serveur dit pourquoi.",
                provider.name
            ))
        }
    })?;
    let paste = matches!(login, Login::Paste(_));
    let shown = Arc::new(Mutex::new(SignInView {
        state: SignInState::Starting,
        url: None,
        code: None,
        paste,
        message: None,
    }));
    let (send_code, code) = oneshot::channel();
    let logins = crate::codex::Logins {
        data: settings.logins.data.clone(),
        path: settings.logins.path.clone(),
        env: settings.logins.env.clone(),
        opencode: settings.logins.opencode.clone(),
    };
    let task = tokio::spawn(run_sign_in(
        login,
        code,
        shown.clone(),
        logins,
        provider,
        name.clone(),
    ));
    sign_ins.insert(
        name,
        Attempt {
            shown,
            code: paste.then_some(send_code),
            task,
        },
    );
    Ok(StatusCode::NO_CONTENT)
}

async fn run_sign_in(
    login: Login,
    code: oneshot::Receiver<SecretString>,
    shown: Arc<Mutex<SignInView>>,
    logins: crate::codex::Logins,
    provider: &'static Provider,
    account: String,
) {
    let ran = login
        .run(code, |challenge| {
            let mut view = lock(&shown);
            view.state = SignInState::Waiting;
            match challenge {
                Challenge::Device(device) => {
                    view.url = Some(device.url);
                    view.code = Some(device.code);
                }
                Challenge::Paste(url) => view.url = Some(url),
            }
        })
        .await;
    let ended = match ran {
        Ok(()) => match login {
            Login::Device(_login) => logins.keep(provider, &account),
            Login::Paste(login) => (login.install)(),
        }
        .map_err(|error| {
            let message = "La connexion a réussi, mais Fronde n'a pas pu l'enregistrer.";
            (error, message)
        }),
        Err(error) => {
            let message =
                if error.downcast_ref::<LoginFailure>() == Some(&LoginFailure::NotCompleted) {
                    "Code refusé ou expiré : recommence."
                } else {
                    "La connexion n'a pas pu démarrer : vérifie le réseau et le programme du \
                 fournisseur."
                };
            Err((error, message))
        }
    };
    let mut view = lock(&shown);
    view.url = None;
    view.code = None;
    match ended {
        Ok(()) => {
            tracing::info!("the {} account {account} is signed in", provider.name);
            view.state = SignInState::Done;
        }
        Err((error, message)) => {
            tracing::warn!("the sign-in of the account {account} failed: {error:#}");
            view.state = SignInState::Failed;
            view.message = Some(message);
        }
    }
}

async fn stop_sign_in(State(web): State<Arc<Web>>, Path(name): Path<String>) -> StatusCode {
    web.settings.stop(&name);
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    model: String,
}

/// Sets the model of an OpenCode account's threads that name none; an empty one removes it.
async fn set_model(
    State(web): State<Arc<Web>>,
    Path(name): Path<String>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    let sent: Model = body(&bytes)?;
    let model = sent.model.trim();
    let settings = &web.settings;
    let _writes = settings.writes.lock().await;
    let (path, base) = settings.file()?;
    config_edit::set_account_model(
        path,
        base,
        &name,
        (!model.is_empty()).then_some(model),
        config_edit::write_atomic,
    )?;
    tracing::info!("the settings page set the model of the account {name}");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Code {
    code: Zeroizing<String>,
}

/// The secret a person pasted: one line, without the spaces around it.
fn pasted(text: &str, what: &str) -> Result<SecretString, Failure> {
    let text = text.trim();
    if text.is_empty()
        || text.len() > MAX_PASTED
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(refused(format!(
            "Colle {what}, sur une seule ligne et sans espaces."
        )));
    }
    Ok(SecretString::from(text.to_owned()))
}

async fn send_code(
    State(web): State<Arc<Web>>,
    Path(name): Path<String>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    let sent: Code = body(&bytes)?;
    let code = pasted(&sent.code, "le code d'autorisation")?;
    let sender = lock(&web.settings.sign_ins)
        .get_mut(&name)
        .and_then(|attempt| attempt.code.take())
        .ok_or_else(|| refused("Aucune connexion n'attend de code : recommence la connexion."))?;
    sender
        .send(code)
        .map_err(|_| refused("La connexion est terminée : recommence-la."))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Token {
    token: Zeroizing<String>,
}

/// Stores the API key of a model provider of an OpenCode account, sealed for OpenCode, and
/// names it in the account.
async fn set_key(
    State(web): State<Arc<Web>>,
    Path((name, id)): Path<(String, String)>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    let sent: Token = body(&bytes)?;
    let value = pasted(&sent.token, "la clé d'API")?;
    let value = crate::opencode_key_value(value).map_err(|_| {
        refused(
            "C'est le jeton d'un abonnement Claude : il va dans un compte Claude, pas dans \
             OpenCode. Colle une clé d'API.",
        )
    })?;
    if !fronde_hub::opencode::is_model_provider(&id) {
        return Err(refused(
            "L'identifiant d'un fournisseur de modèles est celui d'OpenCode, comme openrouter.",
        ));
    }
    let settings = &web.settings;
    let _writes = settings.writes.lock().await;
    let (path, base) = settings.file()?;
    let stored = match settings.account(&name)?.api_keys.get(&id) {
        Some(Secret::Stored { stored }) => stored.clone(),
        _ => format!("opencode_{name}_{id}"),
    };
    fronde_db::secrets::check_name(&stored).map_err(|_| {
        refused(
            "Ce nom de compte est trop long pour enregistrer sa clé : nomme la clé dans \
             fronde.toml, avec api_keys.",
        )
    })?;
    let origin = fronde_hub::origin::Origin::parse(fronde_hub::opencode::ORIGIN)?.to_string();
    let taken = secrets::list(&web.database, secrets::SOURCES)
        .await?
        .into_iter()
        .any(|secret| secret.name == stored && secret.origin != origin);
    if taken {
        return Err(refused(format!(
            "Le secret « {stored} » est enregistré pour un autre service : change le nom dans \
             fronde.toml."
        )));
    }
    config_edit::connect_model_provider(
        path,
        base,
        &name,
        &id,
        Some(&stored),
        config_edit::write_atomic,
    )?;
    let backends = settings.config.master_key_backends()?;
    secrets::store(
        &web.database,
        &backends,
        secrets::SOURCES,
        &stored,
        &origin,
        &value,
    )
    .await?;
    tracing::info!("the settings page stored the key of {id} for the account {name}");
    Ok(StatusCode::NO_CONTENT)
}

/// Stores the token `claude setup-token` printed, sealed for Claude's API.
async fn set_token(
    State(web): State<Arc<Web>>,
    Path(name): Path<String>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    let sent: Token = body(&bytes)?;
    let value = pasted(&sent.token, "le jeton affiché par `claude setup-token`")?;
    let settings = &web.settings;
    let _writes = settings.writes.lock().await;
    let Some(Secret::Stored { stored }) = settings.account(&name)?.token else {
        return Err(refused(
            "Ce compte ne lit pas son jeton dans Fronde : change-le dans son fichier ou sa \
             variable.",
        ));
    };
    let claude = crate::claude_origin()?;
    let taken = secrets::list(&web.database, secrets::SOURCES)
        .await?
        .into_iter()
        .any(|secret| secret.name == stored && secret.origin != claude);
    if taken {
        return Err(refused(format!(
            "Le secret « {stored} » est enregistré pour un autre service : change le nom dans \
             fronde.toml."
        )));
    }
    web.secrets.seal(&stored, &claude, &value, None).await?;
    tracing::info!("the settings page stored the token of the account {name}");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleState {
    enabled: bool,
}

fn missing_schedule() -> Failure {
    Failure::Refused(StatusCode::NOT_FOUND, "Cette tâche n'existe plus.".into())
}

async fn change_schedule(
    State(web): State<Arc<Web>>,
    Path(id): Path<i64>,
    bytes: Bytes,
) -> Result<StatusCode, Failure> {
    let state: ScheduleState = body(&bytes)?;
    let timezone = web.settings.config.data.timezone;
    match schedules::set_enabled(&web.database, id, state.enabled, timezone).await? {
        ScheduleChange::Saved => Ok(StatusCode::NO_CONTENT),
        ScheduleChange::Missing => Err(missing_schedule()),
        ScheduleChange::InvalidRule => Err(refused(
            "La règle n'a pas de prochaine échéance. Recrée la tâche dans la conversation.",
        )),
    }
}

async fn remove_schedule(
    State(web): State<Arc<Web>>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    if !schedules::remove(&web.database, id).await? {
        return Err(missing_schedule());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewPassword {
    current: Zeroizing<String>,
    new: Zeroizing<String>,
    again: Zeroizing<String>,
}

/// Writes the new password to the file `[web] password` names, and signs every browser out but
/// this one, which gets a new cookie (ADR 0003).
async fn change_password(
    State(web): State<Arc<Web>>,
    Extension(machines): Extension<Arc<Machines>>,
    bytes: Bytes,
) -> Result<Response, Failure> {
    let sent: NewPassword = body(&bytes)?;
    let settings = &web.settings;
    let file = password_file(&web).map_err(refused)?;
    let Some(sign_in) = &web.sign_in else {
        return Err(refused("Cette page n'a pas de mot de passe."));
    };
    if sent.new != sent.again {
        return Err(refused("Les deux nouveaux mots de passe sont différents."));
    }
    if sent.new.chars().count() < crate::SHORT_PASSWORD || sent.new.len() > MAX_PASSWORD {
        return Err(refused(format!(
            "Le nouveau mot de passe doit avoir au moins {} caractères.",
            crate::SHORT_PASSWORD
        )));
    }
    if sent.new.chars().any(char::is_control) {
        return Err(refused(
            "Le nouveau mot de passe tient sur une seule ligne.",
        ));
    }
    let new = SecretString::from(sent.new.as_str());
    if crate::check_password(&new, &settings.token).is_err() {
        return Err(refused(
            "Choisis un autre mot de passe que le jeton du serveur (server.token).",
        ));
    }
    match sign_in.check(sent.current).await {
        Checked::Right => {}
        Checked::Wrong => return Err(refused("Le mot de passe actuel est incorrect.")),
        Checked::Busy => {
            return Err(Failure::Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "Une autre vérification est en cours : réessaie dans une seconde.".into(),
            ));
        }
    }
    let _writes = settings.writes.lock().await;
    // A link, as a mounted secret may be, would be replaced by a file: its target would keep the
    // old password.
    let written = std::fs::symlink_metadata(&file).and_then(|metadata| {
        if metadata.is_file() {
            fronde_fs::write_atomic(&file, sent.new.as_bytes())
        } else {
            Err(std::io::Error::other("not a regular file"))
        }
    });
    if let Err(error) = written {
        tracing::error!("cannot write the password file {}: {error}", file.display());
        return Err(refused(format!(
            "Fronde ne peut pas écrire {} : change le mot de passe à la main, puis redémarre.",
            file.display()
        )));
    }
    sign_in.change(&sent.new);
    web.signed_out.send_replace(());
    // The origins of the machines have cookies of their own, which no password signs.
    machines.sessions.end();
    tracing::info!("the settings page changed the web password");
    let mut response = StatusCode::NO_CONTENT.into_response();
    web.sign_cookie(&mut response);
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_policy_needs_a_writing_choice_and_a_reviewer_not_just_steps() {
        let mut threads = ThreadsConfig::default();
        let check = |threads: &ThreadsConfig, state: &str| {
            assert_eq!(json!(review_policy(threads)), json!({ "state": state }));
        };
        threads.team.implement.clear();
        threads.team.mechanical = vec![vec![], vec![]];
        check(&threads, "no_author_choices");
        threads.team.mechanical.push(threads.team.lookup[0].clone());
        threads.team.review = vec![vec![]];
        check(&threads, "no_reviewer_choices");
        threads.team.review.push(threads.team.lookup[0].clone());
        threads.team.escalate = false;
        check(&threads, "retries_disabled");
        threads.team.implement = std::mem::take(&mut threads.team.mechanical);
        check(&threads, "retries_disabled");
        threads.team.cross_review = false;
        check(&threads, "review_disabled");
        threads.max_depth = 0;
        check(&threads, "delegation_disabled");
    }
}
