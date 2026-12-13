//! Threads: Fronde's conversations, each a row of the `threads` table over a stream of its own,
//! with its own agent session. Thread 1 is the main thread, the chat from before threads, over
//! the stream `conversation`; the others use `thread:<id>`. Thread 1 is the home conversation,
//! which is never archived.
//!
//! [`Threads`] is the registry: it makes sure thread 1 exists, opens each thread's [`Assistant`]
//! when it is first needed, and shows every request in the stream of the thread it was asked in.
//!
//! Each thread's agent has its own directories ([`ThreadDirs`]), which its sandbox lets it write,
//! and no other thread's; and each start of an agent process its own hub token ([`Tokens`]),
//! by which the hub knows the thread, revoked when Fronde lets the process go.
//!
//! At most [`Budget::max_running`] agent processes run at once ([`Pool`]), one of them kept for
//! the threads you start; an agent idle for [`Budget::idle_stop`] stops, and resumes its session
//! on the next message.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use anyhow::{Context, bail};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fronde_db::DatabaseConnection;
use fronde_entity::{stream_entries, streams, threads};
use fronde_protocol::team::TeamPolicy;
use fronde_protocol::{
    Card, ModelChoice, Outcome, ProviderChoice, RequestId, ThreadStatus, ThreadSummary,
};
use fronde_requests::{Ask, Caller, Journal, LateAnswer, Redactor, Requests, Waiter};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect,
};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, watch};
use tokio_util::sync::CancellationToken;

pub use fronde_protocol::ThreadId;

use crate::acp::{AgentSpec, Model, OauthToken};
use crate::assistant::{self, Assistant, Connector, Shared, TOPIC};
use crate::attachments::{Attachments, Picked};
use crate::log::{ConversationLog, Entry, Event, TurnOutcome, entry_row, new_log_id, new_stream};
use crate::provider::Provider;
use crate::redact::Needles;
use crate::sign_in::SignIn;
use crate::tokens::Tokens;

mod changes;
mod children;
pub(crate) use children::review_answer;
pub(crate) mod organize;
mod review;
pub use review::OnRejection;
mod schedules;
use schedules::SCHEDULE_CARD_MARGIN;
pub(crate) mod team;
pub(crate) mod wakes;

pub(crate) use children::Handoff;
pub use children::{
    ChildEnd, ChildTask, DEFAULT_CHILD_TURN_TIMEOUT, DEFAULT_CHILD_TURNS_PER_DAY,
    DEFAULT_CHILDREN_KEPT, DEFAULT_CHILDREN_PER_DAY, DEFAULT_CHILDREN_RUNNING, DEFAULT_MAX_DEPTH,
    DEFAULT_RESERVE, DEFAULT_WAKES_WITHOUT_OWNER, Delegation, Limits, MAX_LISTED, Pause,
    StartedChild, TurnResult, final_answer, may_access,
};
pub use fronde_protocol::usage::Background;
use fronde_protocol::usage::{AccountActivity, AccountUsage, background};
pub use organize::Organized;

/// The main thread's title.
const MAIN_TITLE: &str = "Fronde";
/// What `threads.owner` holds, a column from when several people signed in.
const OWNER: &str = "owner";
/// Stream entries read at a time when looking for a turn a stop left open.
const SCAN_PAGE: u64 = 64;

/// Who started a thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartedBy {
    /// The user, from the chat.
    User,
    /// Another thread's agent, whose child it is.
    Thread(ThreadId),
    /// An outside MCP client, by its `clientInfo` name.
    Mcp(String),
    /// A recurring task from the node's schedules table.
    Schedule(i64),
}

impl StartedBy {
    /// As stored in `threads.started_by`.
    pub fn stored(&self) -> String {
        match self {
            Self::User => "user".into(),
            Self::Thread(id) => format!("thread:{id}"),
            Self::Mcp(name) => format!("mcp:{name}"),
            Self::Schedule(id) => format!("schedule:{id}"),
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        if stored == "user" {
            return Some(Self::User);
        }
        if let Some(id) = stored.strip_prefix("thread:") {
            return id.parse().ok().map(|id| Self::Thread(ThreadId(id)));
        }
        if let Some(id) = stored.strip_prefix("schedule:") {
            return id.parse().ok().map(Self::Schedule);
        }
        stored
            .strip_prefix("mcp:")
            .map(|name| Self::Mcp(name.into()))
    }
}

/// A thread as the registry describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRow {
    pub id: ThreadId,
    /// Its stream: `conversation` for the main thread, `thread:<id>` for the others.
    pub topic: String,
    pub title: String,
    pub parent: Option<ThreadId>,
    /// 0 for a user's thread, its parent's plus one for a child.
    pub depth: u32,
    pub started_by: StartedBy,
    pub provider: String,
    pub model: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// When it was archived: an archived thread refuses messages.
    pub archived_at: Option<DateTime<Utc>>,
    /// It stays at the top of the thread list.
    pub pinned: bool,
    /// Until when it is snoozed.
    pub snoozed_until: Option<DateTime<Utc>>,
    /// When it was settled: done for now.
    pub settled_at: Option<DateTime<Utc>>,
    /// When it was marked unread, if no page opened it since.
    pub unread_marked_at: Option<DateTime<Utc>>,
    /// The account picked for it; `None`, or a pick no longer configured, runs it on its
    /// provider's default, looked up at each start ([`Accounts::for_thread`]).
    pub account: Option<String>,
    team_workspace: Option<ThreadId>,
}

impl ThreadRow {
    fn from_model(row: threads::Model) -> anyhow::Result<Self> {
        Ok(Self {
            id: ThreadId(row.id),
            started_by: StartedBy::parse(&row.started_by).with_context(|| {
                format!(
                    "thread {} has an unknown starter {:?}",
                    row.id, row.started_by
                )
            })?,
            depth: u32::try_from(row.depth)
                .with_context(|| format!("thread {} has a negative depth", row.id))?,
            topic: row.topic,
            title: row.title,
            parent: row.parent_id.map(ThreadId),
            provider: row.provider,
            model: row.model,
            created_at: row.created_at,
            updated_at: row.updated_at,
            archived_at: row.archived_at,
            pinned: row.pinned,
            snoozed_until: row.snoozed_until,
            settled_at: row.settled_at,
            unread_marked_at: row.unread_marked_at,
            account: row.account,
            team_workspace: row.team_workspace.map(ThreadId),
        })
    }
}

/// The stream of thread `id`.
pub fn topic_of(id: ThreadId) -> String {
    if id == ThreadId::MAIN {
        TOPIC.into()
    } else {
        format!("thread:{id}")
    }
}

/// A thread's agent's directories: its working directory and its home (with its `TMPDIR`,
/// `tmp`), the only ones of the data directory its sandbox lets it write, and the directory of
/// the files sent to it, which it only reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadDirs {
    pub work: PathBuf,
    pub home: PathBuf,
    /// The files the owner sent to the thread that its agent reads by path
    /// ([`attachments`](crate::attachments)). The agent may read it, not write it.
    pub attachments: PathBuf,
}

/// Thread `id`'s directories in `data_dir`: `agent` and `home` for the main thread, as before
/// threads, and `agent-attachments`; `threads/<id>/work`, `home` and `attachments` for the
/// others.
pub fn thread_dirs(data_dir: &Path, id: ThreadId) -> ThreadDirs {
    if id == ThreadId::MAIN {
        return ThreadDirs {
            work: data_dir.join("agent"),
            home: data_dir.join("home"),
            attachments: data_dir.join("agent-attachments"),
        };
    }
    let thread = data_dir.join("threads").join(id.to_string());
    ThreadDirs {
        work: thread.join("work"),
        home: thread.join("home"),
        attachments: thread.join("attachments"),
    }
}

/// How many agent processes run at once, how long an idle one is kept, and what threads may do
/// with sub-agents: `[threads]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// Agent processes running at once, the main thread's included; at least 1.
    pub max_running: usize,
    /// How long an agent is kept once its turn ended, without a new message.
    pub idle_stop: Duration,
    /// What threads may do with sub-agents.
    pub limits: Limits,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_running: 3,
            idle_stop: Duration::from_secs(10 * 60),
            limits: Limits::default(),
        }
    }
}

/// The agent processes that may run at once. Each running agent holds a [`Slot`]; a turn whose
/// thread has no agent running takes one before its agent starts. When none is free, the pool
/// stops the agent idle for the longest time, never one in a turn; when every agent is in a
/// turn, it waits for one to end. The threads you did not start (sub-agents) share all the slots
/// but one, and never stop the agent of a thread you started: one of your messages always finds
/// a slot that no sub-agent holds.
pub(crate) struct Pool {
    all: Arc<Semaphore>,
    /// For the threads you did not start; `None` when only one agent runs at once, which they
    /// then wait for like any other turn.
    others: Option<Arc<Semaphore>>,
    idle_stop: Duration,
    /// The open threads' assistants, among which an idle agent is stopped to make room.
    members: Mutex<Vec<Weak<Assistant>>>,
    /// Woken when a turn ends: its agent, now idle, may be stopped for a waiting turn.
    turn_ended: Notify,
}

/// A running agent's place in the [`Pool`], given back when the agent stops.
pub(crate) struct Slot {
    _all: OwnedSemaphorePermit,
    _other: Option<OwnedSemaphorePermit>,
}

impl Pool {
    fn new(budget: Budget) -> Arc<Self> {
        let max = budget.max_running.max(1);
        Arc::new(Self {
            all: Arc::new(Semaphore::new(max)),
            others: (max > 1).then(|| Arc::new(Semaphore::new(max - 1))),
            idle_stop: budget.idle_stop,
            members: Mutex::new(Vec::new()),
            turn_ended: Notify::new(),
        })
    }

    pub(crate) fn idle_stop(&self) -> Duration {
        self.idle_stop
    }

    fn register(&self, assistant: &Arc<Assistant>) {
        let mut members = lock(&self.members);
        members.retain(|member| member.strong_count() > 0);
        members.push(Arc::downgrade(assistant));
    }

    /// A turn ended: a turn waiting for a slot may now stop that agent.
    pub(crate) fn turn_ended(&self) {
        self.turn_ended.notify_waiters();
    }

    /// A slot for `me`'s agent, once one is free; with `for_owner`, the kept slot too. A turn
    /// that has to wait says so once in its thread's stream. Dropping the future gives up the
    /// wait.
    pub(crate) async fn acquire(&self, me: &Assistant, for_owner: bool) -> anyhow::Result<Slot> {
        let mut waiting = false;
        // With one slot, none is kept: every thread waits for it alike.
        let reserved = self.others.as_ref().filter(|_| !for_owner);
        let others_only = reserved.is_some();
        let other = match reserved {
            Some(others) => Some(self.take(others, me, others_only, &mut waiting).await?),
            None => None,
        };
        let all = self.take(&self.all, me, others_only, &mut waiting).await?;
        Ok(Slot {
            _all: all,
            _other: other,
        })
    }

    /// A permit of `semaphore`, stopping idle agents to make one free; those of the threads you
    /// did not start only, when `others_only`.
    async fn take(
        &self,
        semaphore: &Arc<Semaphore>,
        me: &Assistant,
        others_only: bool,
        waiting: &mut bool,
    ) -> anyhow::Result<OwnedSemaphorePermit> {
        loop {
            if let Ok(permit) = semaphore.clone().try_acquire_owned() {
                return Ok(permit);
            }
            // Listening before looking for an idle agent: a turn ending meanwhile is not missed.
            let ended = self.turn_ended.notified();
            tokio::pin!(ended);
            ended.as_mut().enable();
            // A slot freed here goes first to a turn already waiting for it: stop the next one.
            while self.stop_idle(me, others_only).await {
                if let Ok(permit) = semaphore.clone().try_acquire_owned() {
                    return Ok(permit);
                }
            }
            if !*waiting {
                *waiting = true;
                me.waiting_for_a_slot().await;
            }
            tokio::select! {
                permit = semaphore.clone().acquire_owned() => {
                    return permit.context("the agent pool was closed");
                }
                () = &mut ended => {}
            }
        }
    }

    /// Stops the agent idle for the longest time, other than `me`'s and never one in a turn;
    /// among the threads you did not start only, when `others_only`. Whether it stopped one.
    async fn stop_idle(&self, me: &Assistant, others_only: bool) -> bool {
        let mut candidates: Vec<Arc<Assistant>> = lock(&self.members)
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|member| {
                !std::ptr::eq(Arc::as_ptr(member), me)
                    && member.agent_running()
                    && !(others_only && member.started_by_user())
            })
            .collect();
        candidates.sort_by_key(|member| member.last_active());
        for candidate in candidates {
            if candidate.stop_agent().await {
                tracing::info!(
                    "stopped the idle agent of thread {} to make room for thread {}'s",
                    candidate.thread(),
                    me.thread()
                );
                return true;
            }
        }
        false
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells the thread lists that a thread changed: a counter that each change moves on.
#[derive(Clone)]
pub(crate) struct Changes(Arc<watch::Sender<u64>>);

impl Changes {
    fn new() -> Self {
        Self(Arc::new(watch::channel(0).0))
    }

    pub(crate) fn notify(&self) {
        self.0.send_modify(|count| *count = count.wrapping_add(1));
    }
}

/// What the thread list shows of a thread whose assistant is not open: read once from its
/// stream, and good until it opens, since only an open thread changes.
#[derive(Clone, Copy, Debug)]
struct Tail {
    outcome: Option<TurnOutcome>,
    at: Option<DateTime<Utc>>,
}

/// `base` bound for one thread: its working directory and home (the base's when `dirs` is none,
/// the main thread's), the directory of the files sent to it in `data_dir`, and its system
/// prompt, a sub-agent's own or the base's. It holds no token and no
/// account: its [`Signer`] resolves them at each start.
fn bound_spec(
    base: &AgentSpec,
    id: ThreadId,
    sub_agent: bool,
    dirs: Option<ThreadDirs>,
    data_dir: &Path,
) -> AgentSpec {
    let system_prompt = match sub_agent {
        true => children::SYSTEM_PROMPT.to_owned(),
        false => base.system_prompt.clone(),
    };
    let (cwd, home) = match dirs {
        Some(ThreadDirs { work, home, .. }) => (work, home),
        None => (base.cwd.clone(), base.home.clone()),
    };
    AgentSpec {
        thread: id,
        cwd,
        home,
        read: vec![thread_dirs(data_dir, id).attachments],
        system_prompt,
        oauth_token: None,
        secret_env: Vec::new(),
        account: None,
        ..base.clone()
    }
}

/// The spec a thread on `provider` starts from: `spec`, or for another provider added to
/// `accounts`, `spec` with that provider and its command. `None` for a provider not configured.
fn provider_spec(spec: &AgentSpec, accounts: &Accounts, provider: &str) -> Option<AgentSpec> {
    if let Some((profile, command)) = accounts
        .providers
        .iter()
        .find(|(profile, _)| profile.id == provider)
    {
        return Some(AgentSpec {
            provider: profile,
            command: command.clone(),
            ..spec.clone()
        });
    }
    (spec.provider.id == provider).then(|| spec.clone())
}

/// How one thread's agent signs in: the account [`Accounts::for_thread`] gives for its provider
/// and its pick, resolved again at each start, before any hub token or process. A provider
/// without an account fails the start ([`crate::acp::NoAccount`]).
pub(crate) struct Signer {
    accounts: Arc<Accounts>,
    provider: String,
    /// The thread's pick, as its row holds it; [`Threads::set_account`] changes both.
    chosen: Mutex<Option<String>>,
}

impl Signer {
    /// The account the thread's agent signs in with now, or why none.
    pub(crate) fn binding(&self) -> anyhow::Result<Binding> {
        let chosen = lock(&self.chosen).clone();
        self.accounts
            .for_thread(&self.provider, chosen.as_deref())
            .cloned()
            .ok_or_else(|| {
                crate::acp::NoAccount {
                    provider: self.provider.clone(),
                }
                .into()
            })
    }

    /// The account's name, when the thread has one now.
    pub(crate) fn account(&self) -> Option<String> {
        self.binding().ok().map(|binding| binding.account)
    }

    /// The thread's account and the model it names, when it names one.
    pub(crate) fn account_model(&self) -> Option<(String, String)> {
        let account = self.account()?;
        let model = self.accounts.models.get(&account)?.clone();
        Some((account, model))
    }

    /// Whether the thread runs on its provider's default account.
    pub(crate) fn on_default(&self) -> bool {
        self.accounts
            .default_of(&self.provider)
            .is_some_and(|default| Some(&default.account) == self.account().as_ref())
    }

    /// The thread's pick changed to `chosen`.
    pub(crate) fn set(&self, chosen: Option<String>) {
        *lock(&self.chosen) = chosen;
    }

    /// How the thread's accounts sign in by device code, if any do.
    pub(crate) fn sign_in(&self) -> Option<&Arc<dyn SignIn>> {
        self.accounts.sign_in.as_ref()
    }

    /// The login lock of `account`, which every thread on it shares.
    pub(crate) fn login_lock(&self, account: &str) -> Arc<LoginLock> {
        lock(&self.accounts.logins)
            .entry(account.to_owned())
            .or_default()
            .clone()
    }
}

/// One account's device code logins, one at a time: a second thread on the account waits for
/// the first one's login instead of showing a card of its own.
#[derive(Debug, Default)]
pub(crate) struct LoginLock {
    lock: tokio::sync::Mutex<()>,
    /// How many logins signed the account in: a thread that waited for the lock and sees a
    /// greater count needs no login of its own.
    signed_in: std::sync::atomic::AtomicU64,
}

impl LoginLock {
    pub(crate) async fn acquire(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.lock.lock().await
    }

    pub(crate) fn signed_in(&self) -> u64 {
        self.signed_in.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn count_sign_in(&self) {
        self.signed_in
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Why a page's thread was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No such thread.
    NotFound,
    /// The thread is archived: read-only.
    Archived,
    /// The home conversation, thread 1, is never archived.
    Main,
    /// Only a root thread can switch accounts.
    SubAgent,
    /// No account of the thread's provider has the name picked.
    UnknownAccount,
    /// A turn runs or waits for an agent in the thread or under it: no switch until it ends.
    Busy,
    /// The owner may choose a model only on their own chats with a matching catalog.
    FixedModel,
    /// Another message already started a turn in this chat.
    ModelBusy,
    /// The chat cursor changed before admission or the log did not confirm the write.
    NotRecorded,
    /// Only the original task thread accepts more messages.
    FollowUp,
    /// A new thread named a provider that is not configured.
    UnknownProvider,
    /// A new thread named a provider with no account; its product name.
    NoAccount(&'static str),
    /// A new thread named a model before the provider's agent said which it offers.
    ModelsUnknown(&'static str),
    /// A new thread named a model that the provider's agent does not offer.
    UnknownModel(&'static str),
    /// A snooze that ends in the past, or too far ahead.
    SnoozeTime,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::FixedModel => "Le modèle de cette conversation ne peut pas être modifié.",
            Self::ModelBusy => "Une réponse est en cours : attends la fin avant d’envoyer.",
            Self::NotRecorded => "Enregistrement non confirmé : vérifie la conversation avant de renvoyer le message.",
            Self::FollowUp => "Écris dans la conversation de la tâche d’origine.",
            Self::UnknownProvider => {
                "Ce fournisseur n'est pas configuré : choisis-en un dans la liste."
            }
            Self::NoAccount(name) => {
                return write!(
                    f,
                    "Aucun abonnement {name} n'est configuré : choisis un autre fournisseur, ou \
                     ajoute un compte dans [accounts] de fronde.toml."
                );
            }
            Self::ModelsUnknown(name) => {
                return write!(
                    f,
                    "Les modèles de {name} ne sont connus qu'après le premier démarrage de son \
                     agent : laisse le modèle par défaut."
                );
            }
            Self::UnknownModel(name) => {
                return write!(
                    f,
                    "{name} ne propose pas ce modèle : choisis-en un dans la liste, ou laisse le \
                     modèle par défaut."
                );
            }
            Self::SnoozeTime => {
                "Choisis une heure à venir, au plus un an plus tard, pour la mise en pause."
            }
            Self::NotFound => "Conversation introuvable.",
            Self::Archived => "Cette conversation est archivée : elle ne reçoit plus de message.",
            Self::Main => "La conversation principale ne s'archive pas.",
            Self::SubAgent => "Seule une conversation sans parent peut changer d'abonnement.",
            Self::UnknownAccount => "Cet abonnement n'est pas configuré.",
            Self::Busy => {
                "Une réponse est en cours dans cette conversation ou un de ses sous-agents : \
                 attends qu'elle finisse pour changer d'abonnement."
            }
        })
    }
}

impl std::error::Error for Refusal {}

/// Which thread's agent holds a hub token, as the hub's gate needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub thread: ThreadId,
    /// The thread's stream.
    pub topic: String,
    /// The seq of the thread's running turn's user message.
    pub turn: Option<u64>,
    /// Whether Fronde gives core memory to the thread's agent itself, in its home's instructions
    /// or its system prompt: the hub's MCP instructions then leave it out.
    pub core_memory_in_home: bool,
}

/// A subscription account, as the threads use it: its name, which its usage is kept under,
/// its provider and its token, read again at each start (`None` only for the legacy form's
/// account without a token: the agent starts unsigned).
#[derive(Clone)]
pub struct Binding {
    pub account: String,
    pub provider: String,
    pub token: Option<OauthToken>,
}

impl std::fmt::Debug for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Binding")
            .field("account", &self.account)
            .field("provider", &self.provider)
            .field("token", &self.token.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// The configured accounts by name, and each provider's default: the one lookup from a thread
/// to the account its agent signs in with ([`Accounts::for_thread`]). With them, the providers
/// threads may run on besides the base spec's, and how an account signs in by device code.
/// Built once from the configuration.
#[derive(Clone, Default)]
pub struct Accounts {
    by_name: std::collections::BTreeMap<String, Binding>,
    /// Provider to its default account.
    defaults: HashMap<String, String>,
    /// Account to the model of its threads that name none.
    models: HashMap<String, String>,
    /// Each provider a thread may run on, with its agent's command: the base spec's with
    /// another provider and command.
    providers: Vec<(&'static Provider, Vec<String>)>,
    sign_in: Option<Arc<dyn SignIn>>,
    /// Each account's login lock, made at its first login.
    logins: Arc<Mutex<HashMap<String, Arc<LoginLock>>>>,
}

impl std::fmt::Debug for Accounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let providers: Vec<_> = self
            .providers
            .iter()
            .map(|(provider, command)| (provider.id, command))
            .collect();
        f.debug_struct("Accounts")
            .field("by_name", &self.by_name)
            .field("defaults", &self.defaults)
            .field("models", &self.models)
            .field("providers", &providers)
            .field("sign_in", &self.sign_in.is_some())
            .finish()
    }
}

impl Accounts {
    /// Threads may run on `provider`, whose agent starts with `command`.
    pub fn add_provider(&mut self, provider: &'static Provider, command: Vec<String>) {
        self.providers.retain(|(known, _)| known.id != provider.id);
        self.providers.push((provider, command));
    }

    /// How accounts sign in by device code.
    pub fn set_sign_in(&mut self, sign_in: Arc<dyn SignIn>) {
        self.sign_in = Some(sign_in);
    }

    /// Adds `binding`. An empty name is no account, never one that every account-less thread
    /// shares: it is left out.
    pub fn insert(&mut self, binding: Binding) {
        if binding.account.is_empty() {
            return;
        }
        self.by_name.insert(binding.account.clone(), binding);
    }

    /// The default account of `provider` is `account`.
    pub fn set_default(&mut self, provider: &str, account: &str) {
        self.defaults
            .insert(provider.to_owned(), account.to_owned());
    }

    /// The threads of `account` that name no model run on `model`.
    pub fn set_account_model(&mut self, account: &str, model: &str) {
        self.models.insert(account.to_owned(), model.to_owned());
    }

    /// The account named `account`, if it is one of `provider`.
    pub fn get(&self, provider: &str, account: &str) -> Option<&Binding> {
        self.by_name
            .get(account)
            .filter(|binding| binding.provider == provider)
    }

    /// The default account of `provider`: the one named, else the only one, else none.
    pub fn default_of(&self, provider: &str) -> Option<&Binding> {
        if let Some(named) = self
            .defaults
            .get(provider)
            .and_then(|account| self.get(provider, account))
        {
            return Some(named);
        }
        let mut accounts = self
            .by_name
            .values()
            .filter(|binding| binding.provider == provider);
        match (accounts.next(), accounts.next()) {
            (Some(only), None) => Some(only),
            _ => None,
        }
    }

    /// The account a thread on `provider` runs on: `chosen`, its pick, while that account is
    /// configured, else the provider's default.
    pub fn for_thread(&self, provider: &str, chosen: Option<&str>) -> Option<&Binding> {
        chosen
            .and_then(|account| self.get(provider, account))
            .or_else(|| self.default_of(provider))
    }

    /// Every account's name.
    pub fn names(&self) -> Vec<String> {
        self.by_name.keys().cloned().collect()
    }
}

pub(crate) enum AccountTurnState {
    Running,
    Idle,
    Queued,
}

/// A subscription account's usage and the current load on its agent processes.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountLoad {
    pub activity: AccountActivity,
    pub default: bool,
    pub usage: Option<AccountUsage>,
    pub background: Background,
}

/// The registry as every thread's assistant reaches it: set once it is made; weak, since it
/// holds the assistants.
pub(crate) type Registry = Arc<OnceLock<Weak<Threads>>>;

/// Every thread, and the [`Assistant`] of each thread opened so far.
pub struct Threads {
    db: DatabaseConnection,
    data_dir: PathBuf,
    /// The files owners send with messages.
    attachments: Attachments,
    /// The main thread's agent spec; another thread's differs by its directories.
    spec: AgentSpec,
    connector: Connector,
    /// The live hub tokens of every thread's agent processes.
    tokens: Tokens,
    /// The agent processes that may run at once.
    pool: Arc<Pool>,
    /// The accounts, and each provider's default.
    accounts: Arc<Accounts>,
    main: Arc<Assistant>,
    /// The threads opened so far, the main one among them. Locked while one is opened, so that
    /// a thread is never opened twice.
    open: tokio::sync::Mutex<HashMap<ThreadId, Arc<Assistant>>>,
    /// The requests the threads ask through; weak, since they hold the registry as their
    /// journal.
    requests: OnceLock<Weak<Requests>>,
    review_owner: OnceLock<String>,
    /// Told when a thread is made, renamed or archived, its status changes, or a card opens or
    /// closes in it.
    changes: Changes,
    /// What the thread list shows of the threads not open, read once from their streams.
    tails: Mutex<HashMap<ThreadId, Tail>>,
    /// What the threads' agents may do with sub-agents: see [`children`].
    children: children::Children,
    team: TeamPolicy,
    /// Itself, as the assistants reach it to wake a parent: see [`wakes`].
    registry: Registry,
}

impl Threads {
    /// Opens the threads stored in `db` and creates the main thread if it is missing.
    /// Other threads open when first needed, or now if a stop left their last turn open, so that
    /// it is closed, or left late answers waiting, so that they are given. Every thread's agent
    /// is started by `connector`, on its first message: the main thread's from `spec`, another
    /// thread's from `spec` with that thread's [`thread_dirs`].
    pub async fn open(
        db: DatabaseConnection,
        data_dir: &Path,
        spec: AgentSpec,
        connector: Connector,
    ) -> anyhow::Result<Arc<Self>> {
        Self::open_with(db, data_dir, spec, connector, Budget::default()).await
    }

    /// [`Threads::open`], with at most `budget.max_running` agents running at once and an idle
    /// one stopped after `budget.idle_stop`.
    pub async fn open_with(
        db: DatabaseConnection,
        data_dir: &Path,
        spec: AgentSpec,
        connector: Connector,
        budget: Budget,
    ) -> anyhow::Result<Arc<Self>> {
        // The account is the spec's own, if it names one.
        let mut accounts = Accounts::default();
        if let Some(account) = spec.account.clone() {
            accounts.insert(Binding {
                account,
                provider: spec.provider.id.to_owned(),
                token: spec.oauth_token.clone(),
            });
        }
        Self::open_accounts(db, data_dir, spec, connector, accounts, budget).await
    }

    /// [`Threads::open_with`] with the configured `accounts`: each thread's agent signs in with
    /// the account [`Accounts::for_thread`] gives for its row, looked up at each start. A thread
    /// without one starts no agent. `spec`'s own token is not used.
    pub async fn open_accounts(
        db: DatabaseConnection,
        data_dir: &Path,
        spec: AgentSpec,
        connector: Connector,
        accounts: Accounts,
        budget: Budget,
    ) -> anyhow::Result<Arc<Self>> {
        Self::open_accounts_with_team(
            db,
            data_dir,
            spec,
            connector,
            accounts,
            budget,
            TeamPolicy::default(),
        )
        .await
    }

    pub async fn open_accounts_with_team(
        db: DatabaseConnection,
        data_dir: &Path,
        spec: AgentSpec,
        connector: Connector,
        accounts: Accounts,
        budget: Budget,
        team: TeamPolicy,
    ) -> anyhow::Result<Arc<Self>> {
        let accounts = Arc::new(accounts);
        ensure_main(&db, spec.provider.id)
            .await
            .context("cannot make the main thread in the database")?;
        // The base every thread's spec is made from holds no token: each is its account's.
        let spec = AgentSpec {
            thread: ThreadId::MAIN,
            oauth_token: None,
            secret_env: Vec::new(),
            account: None,
            ..spec
        };
        let mut main_row = threads::Entity::find_by_id(ThreadId::MAIN.0)
            .one(&db)
            .await?
            .context("the main thread was just made")?;
        // A main thread made for a provider no longer configured moves to the base's provider,
        // the configured default, without the other provider's account, model or session.
        if provider_spec(&spec, &accounts, &main_row.provider).is_none() {
            let mut row: threads::ActiveModel = main_row.into();
            row.provider = Set(spec.provider.id.to_owned());
            row.account = Set(None);
            row.model = Set(None);
            row.session_id = Set(None);
            main_row = row
                .update(&db)
                .await
                .context("cannot move the main thread to the configured provider")?;
        }
        let main_base =
            provider_spec(&spec, &accounts, &main_row.provider).unwrap_or_else(|| spec.clone());
        let main_spec = bound_spec(&main_base, ThreadId::MAIN, false, None, data_dir);
        let main_signer = Signer {
            accounts: accounts.clone(),
            provider: main_row.provider,
            chosen: Mutex::new(main_row.account),
        };
        let tokens = Tokens::new();
        let attachments = Attachments::new(db.clone(), data_dir);
        let pool = Pool::new(budget);
        let changes = Changes::new();
        let handoff = Arc::new(Handoff::default());
        let registry = Registry::default();
        let shared = Shared {
            db: db.clone(),
            connector: connector.clone(),
            tokens: tokens.clone(),
            pool: pool.clone(),
            changes: changes.clone(),
            handoff: handoff.clone(),
            registry: registry.clone(),
            limits: budget.limits,
            team_follow_up: false,
            attachments: attachments.clone(),
        };
        let main_log = ConversationLog::open(&db, TOPIC).await?;
        let main = Assistant::new(
            ThreadId::MAIN,
            main_log,
            main_spec,
            main_signer,
            shared,
            false,
            StartedBy::User,
            None,
            None,
            false,
        );
        main.recover().await;
        pool.register(&main);
        let threads = Arc::new(Self {
            db,
            data_dir: data_dir.to_path_buf(),
            attachments,
            spec,
            connector,
            tokens,
            pool,
            accounts,
            open: tokio::sync::Mutex::new(HashMap::from([(ThreadId::MAIN, main.clone())])),
            main,
            requests: OnceLock::new(),
            review_owner: OnceLock::new(),
            changes,
            tails: Mutex::new(HashMap::new()),
            children: children::Children::new(handoff, budget.limits),
            team,
            registry: registry.clone(),
        });
        // Set before any thread but the main one opens: a turn's end may wake its parent.
        let _ = registry.set(Arc::downgrade(&threads));
        let parents = threads.parents().await?;
        for row in threads.list(false).await? {
            if row.id == ThreadId::MAIN {
                continue;
            }
            // A parent may have wakes waiting, which only its whole stream tells: it opens now,
            // and its wakes run once the requests are set.
            if parents.contains(&row.id) {
                threads.assistant(row.id).await?;
                continue;
            }
            match left_waiting(&threads.db, &row.topic).await {
                Ok(true) => {
                    threads.assistant(row.id).await?;
                }
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    "cannot tell whether thread {} was stopped in the middle of a turn or with \
                     late answers waiting: {error:#}",
                    row.id
                ),
            }
        }
        Ok(threads)
    }

    /// The threads some thread is the parent of.
    async fn parents(&self) -> anyhow::Result<std::collections::HashSet<ThreadId>> {
        let parents: Vec<Option<i64>> = threads::Entity::find()
            .select_only()
            .column(threads::Column::ParentId)
            .filter(threads::Column::ParentId.is_not_null())
            .distinct()
            .into_tuple()
            .all(&self.db)
            .await?;
        Ok(parents.into_iter().flatten().map(ThreadId).collect())
    }

    /// The files owners send with messages.
    pub fn attachments(&self) -> &Attachments {
        &self.attachments
    }

    /// The main thread's assistant.
    pub fn main(&self) -> Arc<Assistant> {
        self.main.clone()
    }

    /// The requests every thread asks through: see [`Assistant::set_requests`]. Set once. The
    /// wakes a stop left waiting run from then on.
    pub async fn set_requests(&self, requests: &Arc<Requests>) {
        let open = self.open.lock().await;
        if self.requests.set(Arc::downgrade(requests)).is_err() {
            tracing::warn!("the threads' requests were already set");
            return;
        }
        for assistant in open.values() {
            assistant.set_requests(requests);
        }
    }

    /// The assistant of thread `id`, opened now if it was not; `None` when there is no such
    /// thread. A sub-agent's turn that a stop left open is closed as failed when it opens, and
    /// its parent told so.
    pub async fn assistant(&self, id: ThreadId) -> anyhow::Result<Option<Arc<Assistant>>> {
        let (assistant, interrupted) = match self.open_assistant(id).await? {
            Some(opened) => opened,
            None => return Ok(None),
        };
        // Once the thread is in `open`, which the parent's wake goes through.
        if let Some(answer) = interrupted
            && !assistant.is_team_follow_up()
            && let Err(error) = Box::pin(self.child_ended(id, TurnOutcome::Error, &answer)).await
        {
            tracing::error!(
                "cannot tell the parent of thread {id} that its interrupted turn failed: {error:#}"
            );
        }
        Ok(Some(assistant))
    }

    /// [`Threads::assistant`], with the final answer of a turn a stop left open, when it was
    /// opened now and closed so.
    async fn open_assistant(
        &self,
        id: ThreadId,
    ) -> anyhow::Result<Option<(Arc<Assistant>, Option<String>)>> {
        let mut open = self.open.lock().await;
        if let Some(assistant) = open.get(&id) {
            return Ok(Some((assistant.clone(), None)));
        }
        let Some(row) = self.get(id).await? else {
            return Ok(None);
        };
        let spec = self.checked_spec(&row)?;
        let scheduled = self.schedule_run(id).await?.is_some();
        let log = ConversationLog::open(&self.db, &row.topic).await?;
        let assistant = self.assistant_from_log(&row, spec, log, scheduled);
        let interrupted = assistant.recover().await;
        self.register_open(&mut open, &assistant);
        Ok(Some((assistant, interrupted)))
    }

    fn checked_spec(&self, row: &ThreadRow) -> anyhow::Result<AgentSpec> {
        // A thread stored for a provider not configured would get another's permission rules
        // and sign-in, so it does not open.
        self.spec_for(row).with_context(|| {
            format!(
                "thread {} uses the provider {:?}, which is not configured; configured: {}",
                row.id,
                row.provider,
                self.providers().join(", ")
            )
        })
    }

    fn assistant_from_log(
        &self,
        row: &ThreadRow,
        spec: AgentSpec,
        log: ConversationLog,
        scheduled: bool,
    ) -> Arc<Assistant> {
        let shared = Shared {
            db: self.db.clone(),
            connector: self.connector.clone(),
            tokens: self.tokens.clone(),
            pool: self.pool.clone(),
            changes: self.changes.clone(),
            handoff: self.children.handoff.clone(),
            registry: self.registry.clone(),
            limits: self.limits(),
            team_follow_up: row.team_workspace.is_some(),
            attachments: self.attachments.clone(),
        };
        // Only a thread's sub-agent wakes its parent.
        let parent = match row.started_by {
            StartedBy::Thread(starter)
                if row.parent == Some(starter) && row.team_workspace.is_none() =>
            {
                Some(starter)
            }
            _ => None,
        };
        let turn_timeout = if scheduled {
            Some(self.limits().scheduled_turn_timeout())
        } else {
            row.parent.map(|_| self.limits().child_turn_timeout)
        };
        let signer = Signer {
            accounts: self.accounts.clone(),
            provider: row.provider.clone(),
            chosen: Mutex::new(row.account.clone()),
        };
        Assistant::new(
            row.id,
            log,
            spec,
            signer,
            shared,
            row.archived_at.is_some(),
            row.started_by.clone(),
            parent,
            turn_timeout,
            scheduled,
        )
    }

    fn register_open(
        &self,
        open: &mut HashMap<ThreadId, Arc<Assistant>>,
        assistant: &Arc<Assistant>,
    ) {
        self.pool.register(assistant);
        if let Some(requests) = self.requests.get().and_then(Weak::upgrade) {
            assistant.set_requests(&requests);
        }
        open.insert(assistant.thread(), assistant.clone());
    }

    /// The subscription account thread `row` spends: the key of its usage readings, of the
    /// reserve and of the daily counts that stand in for it, and the account its agent signs in
    /// with. `None` when it has none now, and then nothing runs on any.
    pub fn account(&self, row: &ThreadRow) -> Option<String> {
        self.account_on(&row.provider, row.account.as_deref())
    }

    /// [`Threads::account`] for a thread on `provider` picked onto `chosen`:
    /// [`Accounts::for_thread`].
    pub fn account_on(&self, provider: &str, chosen: Option<&str>) -> Option<String> {
        self.accounts
            .for_thread(provider, chosen)
            .map(|binding| binding.account.clone())
    }

    /// The accounts, and each provider's default.
    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// How thread `row`'s agent starts: its provider's spec, with the thread's own directories
    /// (the base's for the main thread; a team follow-up shares its original task's working
    /// directory) and scope name, and a sub-agent's own system prompt: see [`bound_spec`]. Its
    /// account is its [`Signer`]'s. `None` when its provider is not configured.
    fn spec_for(&self, row: &ThreadRow) -> Option<AgentSpec> {
        let base = provider_spec(&self.spec, &self.accounts, &row.provider)?;
        let dirs = (row.id != ThreadId::MAIN).then(|| {
            let mut dirs = thread_dirs(&self.data_dir, row.id);
            if let Some(workspace) = row.team_workspace {
                dirs.work = thread_dirs(&self.data_dir, workspace).work;
            }
            dirs
        });
        Some(bound_spec(
            &base,
            row.id,
            row.parent.is_some(),
            dirs,
            &self.data_dir,
        ))
    }

    /// Where the working directory of thread `id` is, as the data directory and the path below
    /// it, so that a reader can refuse a link in each part of that path. A team follow-up's is
    /// its original task's. `None` when no thread has that id. The directory exists only once the
    /// thread's agent started.
    pub async fn working_folder(&self, id: ThreadId) -> anyhow::Result<Option<(PathBuf, PathBuf)>> {
        let Some(row) = self.get(id).await? else {
            return Ok(None);
        };
        let work = thread_dirs(&self.data_dir, row.team_workspace.unwrap_or(row.id)).work;
        let below = work.strip_prefix(&self.data_dir)?.to_path_buf();
        Ok(Some((self.data_dir.clone(), below)))
    }

    /// The providers a thread may run on: the base spec's first, then the others added.
    pub fn providers(&self) -> Vec<&'static str> {
        let mut providers = vec![self.spec.provider.id];
        for (provider, _) in &self.accounts.providers {
            if !providers.contains(&provider.id) {
                providers.push(provider.id);
            }
        }
        providers
    }

    /// The thread whose agent process holds the hub token `given`, with its stream and running
    /// turn; `None` for any other value, a revoked token's among them. The token is the only
    /// thing that names a thread to the hub.
    pub async fn holder(&self, given: &[u8]) -> Option<Holder> {
        let thread = self.tokens.lookup(given)?;
        // A live token's agent runs, so its thread is open.
        let assistant = self.open.lock().await.get(&thread).cloned()?;
        Some(Holder {
            thread,
            topic: assistant.topic().to_owned(),
            turn: assistant.current_turn().await,
            core_memory_in_home: assistant.provider().home_files.is_some(),
        })
    }

    /// Opens `ask`, a request thread `thread`'s agent makes through the hub during its turn
    /// [`Ask::turn`]: see [`Assistant::ask_during`]. `None`, with nothing asked, when that turn
    /// is over or ending, or the thread is not open (its agent runs no turn).
    pub async fn ask_during(&self, thread: ThreadId, ask: Ask) -> anyhow::Result<Option<Waiter>> {
        let assistant = self.open.lock().await.get(&thread).cloned();
        match assistant {
            Some(assistant) => assistant.ask_during(ask).await,
            None => Ok(None),
        }
    }

    /// Whether this exact live turn started with a message from the owner's chat.
    pub async fn is_chat_turn(&self, thread: ThreadId, seq: u64) -> bool {
        let assistant = self.open.lock().await.get(&thread).cloned();
        match assistant {
            Some(assistant) => assistant.is_chat_turn(seq).await,
            None => false,
        }
    }

    /// [`Assistant::is_owner_turn`] of `thread`'s agent; false for a thread that is not open.
    pub async fn is_owner_turn(&self, thread: ThreadId, turn: Option<u64>) -> bool {
        let assistant = self.open.lock().await.get(&thread).cloned();
        match assistant {
            Some(assistant) => assistant.is_owner_turn(turn).await,
            None => false,
        }
    }

    /// [`Assistant::owner_turn`] of `thread`'s agent; `None` for a thread that is not open.
    pub async fn owner_turn(
        &self,
        thread: ThreadId,
        turn: Option<u64>,
    ) -> Option<CancellationToken> {
        let assistant = self.open.lock().await.get(&thread).cloned();
        match assistant {
            Some(assistant) => assistant.owner_turn(turn).await,
            None => None,
        }
    }

    /// How thread `id`'s agent starts: its provider, directories and `[agent] env`, with no
    /// token. `None` for a thread that does not exist or whose provider is not configured.
    pub async fn spec_of(&self, id: ThreadId) -> anyhow::Result<Option<AgentSpec>> {
        Ok(self.get(id).await?.and_then(|row| self.spec_for(&row)))
    }

    /// The live hub tokens of the threads' agent processes.
    pub fn tokens(&self) -> &Tokens {
        &self.tokens
    }

    /// The thread over the stream `topic`.
    async fn id_of_topic(&self, topic: &str) -> anyhow::Result<Option<ThreadId>> {
        Ok(threads::Entity::find()
            .filter(threads::Column::Topic.eq(topic))
            .one(&self.db)
            .await?
            .map(|row| ThreadId(row.id)))
    }

    /// The assistant of the thread over the stream `topic`.
    async fn by_topic(&self, topic: &str) -> anyhow::Result<Option<Arc<Assistant>>> {
        if topic == TOPIC {
            return Ok(Some(self.main()));
        }
        let row = threads::Entity::find()
            .filter(threads::Column::Topic.eq(topic))
            .one(&self.db)
            .await?;
        match row {
            Some(row) => self.assistant(ThreadId(row.id)).await,
            None => Ok(None),
        }
    }

    /// Makes a thread, child of `parent` if any, over a new stream of its own.
    pub async fn create(
        &self,
        started_by: StartedBy,
        parent: Option<ThreadId>,
        title: &str,
    ) -> anyhow::Result<ThreadRow> {
        let transaction = fronde_db::begin_write(&self.db).await?;
        let (row, _) = self
            .insert(&transaction, started_by, parent, None, title, None, None)
            .await?;
        transaction.commit().await?;
        self.changes.notify();
        Ok(row)
    }

    /// Makes a thread from the chat, titled after its first message `text`: the thread
    /// [`ClientMsg::Create`](fronde_protocol::ClientMsg::Create) `client_id` asks for, on
    /// `provider` and `model` ([`Threads::choices`]). When that `client_id` already made a
    /// thread not archived (a retry after a lost reply), that thread, and `false`: its first
    /// message was saved and is not sent again. A provider or model it cannot run on is a
    /// [`Refusal`], and a file of `files` that cannot go with the message an
    /// [`Unavailable`](crate::attachments::Unavailable). A message with no text titles the
    /// thread after its first file.
    pub async fn create_from_chat(
        &self,
        client_id: &str,
        text: &str,
        provider: Option<&str>,
        model: Option<&str>,
        files: &Picked,
    ) -> anyhow::Result<(ThreadRow, bool)> {
        // Read before the transaction, which holds the write lock; a retry ignores it.
        let checked = self.check_choice(provider, model).await;
        // Same order as archive. Keep another page from opening or archiving the new thread
        // between its commit and its first turn.
        let _starting = self.children.starting.lock().await;
        let mut open = self.open.lock().await;
        let transaction = fronde_db::begin_write(&self.db).await?;
        let earlier = threads::Entity::find()
            .filter(threads::Column::StartedBy.eq(StartedBy::User.stored()))
            .filter(threads::Column::ClientRequestId.eq(client_id))
            .filter(threads::Column::ArchivedAt.is_null())
            .one(&transaction)
            .await?;
        if let Some(earlier) = earlier {
            return Ok((ThreadRow::from_model(earlier)?, false));
        }
        checked?;
        // Checked before the thread is made: refused files leave no empty thread.
        let checked_files = Attachments::check(&transaction, files).await?;
        let title = match checked_files.first() {
            Some(file) if text.trim().is_empty() => fronde_protocol::first_title(&file.name),
            _ => fronde_protocol::first_title(text),
        };
        let (mut row, log_id) = self
            .insert(
                &transaction,
                StartedBy::User,
                None,
                provider,
                &title,
                Some(client_id),
                None,
            )
            .await?;
        if let Some(model) = model {
            threads::Entity::update_many()
                .col_expr(threads::Column::Model, Expr::value(model.to_owned()))
                .filter(threads::Column::Id.eq(row.id.0))
                .exec(&transaction)
                .await?;
            row.model = Some(model.to_owned());
        }
        let first = Entry {
            seq: 1,
            at: row.created_at,
            event: Event::User {
                text: text.to_owned(),
                by: None,
                attachments: Attachments::claim(&transaction, files, row.id).await?,
            },
        };
        stream_entries::Entity::insert(entry_row(&row.topic, &first)?)
            .exec(&transaction)
            .await?;
        let spec = self.checked_spec(&row)?;
        let log = ConversationLog::from_entries(
            self.db.clone(),
            row.topic.clone(),
            log_id,
            vec![first.clone()],
        );
        let assistant = self.assistant_from_log(&row, spec, log, false);
        transaction.commit().await?;
        // Everything needed to make the committed turn live is ready. Do not query the
        // database again between COMMIT and publishing the turn.
        self.register_open(&mut open, &assistant);
        assistant.start_created(first);
        self.changes.notify();
        Ok((row, true))
    }

    /// What a new thread may run on: each provider with an account, the default first, with the
    /// models its agent offered when it last started.
    pub async fn choices(&self) -> anyhow::Result<Vec<ProviderChoice>> {
        let mut choices = Vec::new();
        for id in self.providers() {
            if self.account_on(id, None).is_none() {
                continue;
            }
            let models = self.models(id).await?;
            choices.push(ProviderChoice {
                id: id.to_owned(),
                name: product_name(id).to_owned(),
                models: models
                    .into_iter()
                    .map(|model| ModelChoice {
                        id: model.id,
                        name: model.name,
                    })
                    .collect(),
            });
        }
        Ok(choices)
    }

    /// The catalog shown for OpenCode belongs to its default account, not to the others.
    fn can_choose_model(&self, row: &ThreadRow) -> bool {
        row.started_by == StartedBy::User
            && row.parent.is_none()
            && row.archived_at.is_none()
            && row.team_workspace.is_none()
            && self
                .accounts
                .for_thread(&row.provider, row.account.as_deref())
                .is_some_and(|binding| {
                    row.provider != Provider::OPENCODE.id
                        || self
                            .accounts
                            .default_of(&row.provider)
                            .is_some_and(|default| default.account == binding.account)
                })
    }

    /// Admit a plain owner message only on the log the page saw, under the same lock as
    /// model changes, archival and account selection. A receipt is not a provider reply.
    pub async fn send_with_receipt(
        &self,
        id: ThreadId,
        log_id: &str,
        last_seq: u64,
        text: String,
        files: Picked,
    ) -> anyhow::Result<u64> {
        let _starting = self.children.starting.lock().await;
        if self.existing(id).await?.archived_at.is_some() {
            bail!(Refusal::Archived);
        }
        let assistant = self.assistant(id).await?.ok_or(Refusal::NotFound)?;
        if assistant.log().log_id() != log_id {
            bail!(Refusal::NotRecorded);
        }
        let submission = assistant::Submission::ChatAfter(files, last_seq);
        match assistant
            .try_send_with(text, submission, None, None, None)
            .await
        {
            Ok(Some(seq)) => Ok(seq),
            Ok(None) | Err(assistant::Refused::FilesFailed) => bail!(Refusal::NotRecorded),
            Err(assistant::Refused::Busy) => bail!(Refusal::ModelBusy),
            Err(assistant::Refused::Archived) => bail!(Refusal::Archived),
            Err(assistant::Refused::TeamFollowUp) => bail!(Refusal::FollowUp),
            Err(assistant::Refused::Files) => bail!(crate::attachments::Unavailable),
        }
    }

    /// Sends an owner message with its model request. The account and archive cannot change
    /// between checking the choice and admitting the turn. No lock is held for an ACP request.
    pub async fn send_on_model(
        &self,
        id: ThreadId,
        provider: &str,
        model: String,
        text: String,
        files: Picked,
    ) -> anyhow::Result<(u64, String)> {
        let _starting = self.children.starting.lock().await;
        let row = self.existing(id).await?;
        if row.archived_at.is_some() {
            bail!(Refusal::Archived);
        }
        if provider != row.provider || !self.can_choose_model(&row) {
            bail!(Refusal::FixedModel);
        }
        self.check_choice(Some(&row.provider), Some(&model)).await?;
        let assistant = self.assistant(id).await?.ok_or(Refusal::NotFound)?;
        match assistant
            .try_send_with(
                text,
                assistant::Submission::Chat(files),
                None,
                None,
                Some(model),
            )
            .await
        {
            Ok(Some(seq)) => Ok((seq, assistant.log().log_id().to_owned())),
            Ok(None) | Err(assistant::Refused::FilesFailed) => {
                bail!("cannot save the owner message")
            }
            Err(assistant::Refused::Busy) => bail!(Refusal::ModelBusy),
            Err(assistant::Refused::Archived) => bail!(Refusal::Archived),
            Err(assistant::Refused::TeamFollowUp) => bail!(Refusal::FixedModel),
            Err(assistant::Refused::Files) => bail!(crate::attachments::Unavailable),
        }
    }

    /// Whether a new thread may run on `provider` with `model`, absent ones being the defaults:
    /// the checks of `threads_start`, but that the owner starts the turn, so a provider that
    /// runs no background turn is allowed. A [`Refusal`] else.
    async fn check_choice(
        &self,
        provider: Option<&str>,
        model: Option<&str>,
    ) -> anyhow::Result<()> {
        if provider.is_none() && model.is_none() {
            return Ok(());
        }
        let provider = provider.unwrap_or(self.spec.provider.id);
        let Some(id) = self.providers().into_iter().find(|id| *id == provider) else {
            bail!(Refusal::UnknownProvider);
        };
        if self.account_on(id, None).is_none() {
            bail!(Refusal::NoAccount(product_name(id)));
        }
        if let Some(model) = model {
            let offered = self.models(id).await?;
            if offered.is_empty() {
                bail!(Refusal::ModelsUnknown(product_name(id)));
            }
            if !offered.iter().any(|offered| offered.id == model) {
                bail!(Refusal::UnknownModel(product_name(id)));
            }
        }
        Ok(())
    }

    /// Inserts a thread's stream and row within `transaction`, which holds the write lock.
    /// Returns the row and stream's log id. It runs on `provider`, by default its parent's,
    /// or the base spec's for a thread without one.
    #[allow(clippy::too_many_arguments)]
    async fn insert(
        &self,
        transaction: &sea_orm::DatabaseTransaction,
        started_by: StartedBy,
        parent: Option<ThreadId>,
        provider: Option<&str>,
        title: &str,
        client_request_id: Option<&str>,
        chosen_account: Option<&str>,
    ) -> anyhow::Result<(ThreadRow, String)> {
        Self::insert_with(
            transaction,
            &self.data_dir,
            self.spec.provider.id,
            started_by,
            parent,
            provider,
            title,
            client_request_id,
            chosen_account,
        )
        .await
    }

    /// Reserves a fresh owner thread for an offline command holding the node lock. The caller
    /// prepares its files and records the binding before committing the returned transaction.
    /// No registry, agent, account secrets or pending wakes are opened by the command.
    pub async fn prepare_owner_thread(
        db: &DatabaseConnection,
        data_dir: &Path,
        provider: &str,
        title: &str,
    ) -> anyhow::Result<(sea_orm::DatabaseTransaction, ThreadId)> {
        let title = fronde_protocol::check_title(title).map_err(anyhow::Error::msg)?;
        ensure_main(db, provider).await?;
        let transaction = fronde_db::begin_write(db).await?;
        let (row, _) = Self::insert_with(
            &transaction,
            data_dir,
            provider,
            StartedBy::User,
            None,
            None,
            &title,
            None,
            None,
        )
        .await?;
        Ok((transaction, row.id))
    }

    #[allow(clippy::too_many_arguments)]
    async fn insert_with(
        transaction: &sea_orm::DatabaseTransaction,
        data_dir: &Path,
        default_provider: &str,
        started_by: StartedBy,
        parent: Option<ThreadId>,
        provider: Option<&str>,
        title: &str,
        client_request_id: Option<&str>,
        chosen_account: Option<&str>,
    ) -> anyhow::Result<(ThreadRow, String)> {
        let (depth, provider, account) = match parent {
            Some(parent) => {
                let row = threads::Entity::find_by_id(parent.0)
                    .one(transaction)
                    .await?
                    .with_context(|| format!("no thread {parent}"))?;
                let provider = provider.unwrap_or(&row.provider).to_owned();
                // Without a pick, inherit the parent's account on the same provider.
                let account = row.account.filter(|_| row.provider == provider);
                (row.depth + 1, provider, account)
            }
            None => (0, provider.unwrap_or(default_provider).to_owned(), None),
        };
        // The topic names the id and must exist as a stream before the row. Pick an unused
        // number above the last one while holding the database write lock.
        let last: Option<i64> = threads::Entity::find()
            .select_only()
            .column_as(threads::Column::Id.max(), "max")
            .into_tuple()
            .one(transaction)
            .await?
            .flatten();
        let id = next_thread_id(data_dir, last.unwrap_or(ThreadId::MAIN.0))?;
        let topic = topic_of(id);
        let log_id = new_log_id();
        streams::Entity::insert(new_stream(&topic, &log_id))
            .exec(transaction)
            .await?;
        let now = Utc::now();
        let row = threads::ActiveModel {
            id: Set(id.0),
            topic: Set(topic),
            title: Set(title.into()),
            parent_id: Set(parent.map(|parent| parent.0)),
            depth: Set(depth),
            owner: Set(OWNER.into()),
            started_by: Set(started_by.stored()),
            provider: Set(provider),
            model: Set(None),
            session_id: Set(None),
            client_request_id: Set(client_request_id.map(str::to_owned)),
            created_at: Set(now),
            updated_at: Set(now),
            archived_at: Set(None),
            pinned: Set(false),
            snoozed_until: Set(None),
            settled_at: Set(None),
            unread_marked_at: Set(None),
            account: Set(chosen_account.map(str::to_owned).or(account)),
            team_workspace: Set(None),
        };
        let row = threads::Entity::insert(row)
            .exec_with_returning(transaction)
            .await?;
        Ok((ThreadRow::from_model(row)?, log_id))
    }

    /// Sets the model thread `id`'s agent runs, `None` for the agent's default. It applies from
    /// the agent's next start, after its session opens or resumes; a model the agent does not
    /// offer then fails that start, saying which it offers.
    pub async fn set_model(&self, id: ThreadId, model: Option<&str>) -> anyhow::Result<()> {
        self.update(
            id,
            threads::Column::Model,
            Expr::value(model.map(str::to_owned)),
        )
        .await
    }

    /// Puts root thread `id` and every thread under it on `account`, one of its provider, or
    /// back on that provider's default with `None`: in one
    /// transaction, under the lock sub-agents start under, so that a sub-agent made meanwhile
    /// copies the new pick unless it selects an account. Refused while a turn runs or
    /// waits for an agent anywhere in the tree. The tree's idle agents stop: the next message
    /// starts on the new account, resuming the same session in the same home. Each refusal is a
    /// [`Refusal`].
    pub async fn set_account(&self, id: ThreadId, account: Option<&str>) -> anyhow::Result<()> {
        let starting = self.children.starting.lock().await;
        let row = self.existing(id).await?;
        if row.parent.is_some() {
            bail!(Refusal::SubAgent);
        }
        if row.archived_at.is_some() {
            bail!(Refusal::Archived);
        }
        if let Some(account) = account
            && self.accounts.get(&row.provider, account).is_none()
        {
            bail!(Refusal::UnknownAccount);
        }
        let mut tree = vec![row.id];
        tree.extend(self.descendants(id).await?.iter().map(|row| row.id));
        let open: Vec<Arc<Assistant>> = {
            let open = self.open.lock().await;
            tree.iter().filter_map(|id| open.get(id).cloned()).collect()
        };
        if open.iter().any(|assistant| {
            matches!(
                assistant.status(),
                ThreadStatus::Running | ThreadStatus::Queued
            )
        }) {
            bail!(Refusal::Busy);
        }
        let transaction = fronde_db::begin_write(&self.db).await?;
        threads::Entity::update_many()
            .col_expr(
                threads::Column::Account,
                Expr::value(account.map(str::to_owned)),
            )
            .col_expr(threads::Column::UpdatedAt, Expr::value(Utc::now()))
            .filter(threads::Column::Id.is_in(tree.iter().map(|id| id.0)))
            .exec(&transaction)
            .await?;
        transaction.commit().await?;
        for assistant in &open {
            assistant.set_account(account.map(str::to_owned));
            assistant.stop_agent().await;
        }
        drop(starting);
        tracing::info!(
            "thread {id} and the {} thread(s) under it now run on {}",
            tree.len() - 1,
            account.unwrap_or("the default account")
        );
        self.changes.notify();
        Ok(())
    }

    /// The models the agent of `provider` offered when it last started, for choosing one; empty
    /// when none was seen yet.
    pub async fn models(&self, provider: &str) -> anyhow::Result<Vec<Model>> {
        cached_models(&self.db, provider).await
    }

    /// Thread `id`, if there is one.
    pub async fn get(&self, id: ThreadId) -> anyhow::Result<Option<ThreadRow>> {
        threads::Entity::find_by_id(id.0)
            .one(&self.db)
            .await?
            .map(ThreadRow::from_model)
            .transpose()
    }

    /// Every thread, oldest first; the archived ones only if asked.
    pub async fn list(&self, include_archived: bool) -> anyhow::Result<Vec<ThreadRow>> {
        let mut query = threads::Entity::find().order_by_asc(threads::Column::Id);
        if !include_archived {
            query = query.filter(threads::Column::ArchivedAt.is_null());
        }
        query
            .all(&self.db)
            .await?
            .into_iter()
            .map(ThreadRow::from_model)
            .collect()
    }

    pub async fn rename(&self, id: ThreadId, title: &str) -> anyhow::Result<()> {
        self.update(id, threads::Column::Title, Expr::value(title.to_owned()))
            .await?;
        self.changes.notify();
        Ok(())
    }

    /// Thread `id`, else [`Refusal::NotFound`].
    pub async fn existing(&self, id: ThreadId) -> anyhow::Result<ThreadRow> {
        match self.get(id).await? {
            Some(row) => Ok(row),
            None => Err(Refusal::NotFound.into()),
        }
    }

    /// Changes the thread list may show: the counter moves on at each.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.0.subscribe()
    }

    /// Every configured account, in name order. Count running turns, idle connected agent
    /// processes and turns waiting for a pool slot. Use the same watch as the thread list.
    pub fn loads(&self) -> Vec<AccountLoad> {
        let mut counts = HashMap::<_, (usize, usize, usize)>::new();
        for assistant in lock(&self.pool.members).iter().filter_map(Weak::upgrade) {
            if let Some((account, status)) = assistant.account_activity() {
                let (running, idle, queued) = counts.entry(account).or_default();
                match status {
                    AccountTurnState::Running => *running += 1,
                    AccountTurnState::Idle => *idle += 1,
                    AccountTurnState::Queued => *queued += 1,
                }
            }
        }
        let now = Utc::now();
        self.accounts
            .by_name
            .values()
            .map(|binding| {
                let (running, idle, queued) = counts.remove(&binding.account).unwrap_or_default();
                let usage = self
                    .spec
                    .usage
                    .as_ref()
                    .and_then(|book| book.get(&binding.account));
                AccountLoad {
                    activity: AccountActivity {
                        account: binding.account.clone(),
                        provider: binding.provider.clone(),
                        running,
                        idle,
                        queued,
                    },
                    default: self
                        .accounts
                        .default_of(&binding.provider)
                        .is_some_and(|default| default.account == binding.account),
                    background: background(usage.as_ref(), self.limits().reserve, now),
                    usage,
                }
            })
            .collect()
    }

    /// Every thread, archived ones included, oldest first, as the thread list shows them.
    pub async fn summaries(&self) -> anyhow::Result<Vec<ThreadSummary>> {
        let rows = self.list(true).await?;
        let pending = match self.requests.get().and_then(Weak::upgrade) {
            Some(requests) => requests.pending_by_topic().await?,
            None => HashMap::new(),
        };
        let open = self.open.lock().await.clone();
        let mut summaries = Vec::with_capacity(rows.len());
        for row in rows {
            summaries.push(self.summary(row, &open, &pending).await?);
        }
        Ok(summaries)
    }

    /// What the thread list shows of `row`, given the threads open and the cards pending by
    /// stream.
    async fn summary(
        &self,
        row: ThreadRow,
        open: &HashMap<ThreadId, Arc<Assistant>>,
        pending: &HashMap<String, u32>,
    ) -> anyhow::Result<ThreadSummary> {
        let (status, at) = match open.get(&row.id) {
            Some(assistant) => (assistant.status(), assistant.last_activity()),
            None => {
                let tail = self.tail(&row).await?;
                (assistant::status_after(tail.outcome), tail.at)
            }
        };
        Ok(ThreadSummary {
            can_choose_model: self.can_choose_model(&row),
            id: row.id,
            parent: row.parent,
            status,
            open_requests: pending.get(&row.topic).copied().unwrap_or(0),
            updated_at: at.map_or(row.updated_at, |at| at.max(row.updated_at)),
            archived: row.archived_at.is_some(),
            pinned: row.pinned,
            snoozed_until: row.snoozed_until,
            settled: row.settled_at.is_some(),
            unread: row.unread_marked_at.is_some(),
            title: row.title,
            provider: row.provider,
            model: row.model,
        })
    }

    /// What the thread list shows of `row`, a thread not open: read from its stream the first
    /// time.
    async fn tail(&self, row: &ThreadRow) -> anyhow::Result<Tail> {
        if let Some(tail) = lock(&self.tails).get(&row.id) {
            return Ok(*tail);
        }
        let tail = read_tail(&self.db, &row.topic).await?;
        lock(&self.tails).insert(row.id, tail);
        Ok(tail)
    }

    /// Archives thread `id`, or brings it back; an archived thread refuses messages, and its
    /// agent is let go: its running turn cancelled, its hub token revoked at once, its process
    /// stopped. Every sub-agent under it is retired the same way, its turn, cards and the wakes
    /// waiting for it stopped, but stays, not archived, with what it wrote; nothing under an
    /// archived thread is woken, starts or drives a sub-agent. The secrets given in their cards
    /// "for this conversation" are forgotten. None of the turns stopped so wakes a parent; a
    /// sub-agent archived itself is noted in its parent's stream, which it does not wake. The
    /// home conversation, the main thread, is never archived: [`Refusal::Main`].
    ///
    /// Under the lock sub-agents start and are sent messages under: an archive and a start or
    /// a send never interleave.
    pub async fn set_archived(&self, id: ThreadId, archived: bool) -> anyhow::Result<()> {
        if id == ThreadId::MAIN {
            bail!(Refusal::Main);
        }
        let starting = self.children.starting.lock().await;
        let was = self
            .get(id)
            .await?
            .is_some_and(|row| row.archived_at.is_some());
        self.archive_locked(id, archived, &starting).await?;
        drop(starting);
        if archived && !was {
            self.tell_parent_archived(id).await;
        }
        Ok(())
    }

    /// [`Threads::set_archived`], `starting` held, its parent not told.
    pub(super) async fn archive_locked(
        &self,
        id: ThreadId,
        archived: bool,
        starting: &tokio::sync::MutexGuard<'_, ()>,
    ) -> anyhow::Result<()> {
        if !archived {
            self.drop_late_before_unarchive(id).await?;
        }
        let at = archived.then(Utc::now);
        self.update(id, threads::Column::ArchivedAt, Expr::value(at))
            .await?;
        let assistant = self.open.lock().await.get(&id).cloned();
        if let Some(assistant) = &assistant {
            assistant.set_archived(archived);
        }
        if archived {
            // Archived first: a result coming up the tree meanwhile wakes none of it.
            self.stop_tree(id, true, starting).await?;
        }
        self.changes.notify();
        Ok(())
    }

    /// Before thread `id` is brought back: when it is archived, not open, and its stream holds
    /// late answers a stop left waiting (Fronde stopped before the archive dropped them), it
    /// opens while still archived, which drops them in its stream ([`Assistant::recover`]), so
    /// that no later start gives them.
    async fn drop_late_before_unarchive(&self, id: ThreadId) -> anyhow::Result<()> {
        if self.open.lock().await.contains_key(&id) {
            return Ok(());
        }
        let Some(row) = self.get(id).await? else {
            return Ok(());
        };
        if row.archived_at.is_some() && left_waiting(&self.db, &row.topic).await? {
            // A turn a stop left open is closed now; an archived thread's end tells no parent.
            self.open_assistant(id).await?;
        }
        Ok(())
    }

    /// Notes in thread `id`'s parent, when its agent started it, that the user archived it:
    /// a `ChildEnded` entry with the outcome `archived`, which wakes nothing.
    async fn tell_parent_archived(&self, id: ThreadId) {
        let row = match self.get(id).await {
            Ok(Some(row)) => row,
            Ok(None) => return,
            Err(error) => {
                tracing::error!("cannot read the archived thread {id}: {error:#}");
                return;
            }
        };
        let (Some(parent), StartedBy::Thread(starter)) = (row.parent, &row.started_by) else {
            return;
        };
        if *starter != parent || row.team_workspace.is_some() {
            return;
        }
        let assistant = match self.assistant(parent).await {
            Ok(Some(assistant)) => assistant,
            Ok(None) => return,
            Err(error) => {
                tracing::error!(
                    "cannot open thread {parent} to tell it {id} is archived: {error:#}"
                );
                return;
            }
        };
        let (title, _) = fronde_protocol::text::readable(&row.title, fronde_protocol::MAX_TITLE);
        assistant
            .tell(Event::ChildEnded {
                thread: id,
                title,
                outcome: TurnOutcome::Archived,
                summary: String::new(),
                truncated: false,
            })
            .await;
    }

    /// Whether thread `id`, or a thread above it, is archived; `false` for no such thread.
    pub(crate) async fn chain_archived(&self, id: ThreadId) -> anyhow::Result<bool> {
        let mut next = Some(id);
        for _ in 0..children::MAX_CHAIN {
            let Some(id) = next else {
                return Ok(false);
            };
            let Some(row) = self.get(id).await? else {
                return Ok(false);
            };
            if row.archived_at.is_some() {
                return Ok(true);
            }
            next = row.parent;
        }
        // A chain longer than any depth allowed: a damaged database, read as archived.
        Ok(true)
    }

    /// Sets one column of thread `id`, and its `updated_at`.
    async fn update(
        &self,
        id: ThreadId,
        column: threads::Column,
        value: Expr,
    ) -> anyhow::Result<()> {
        let updated = threads::Entity::update_many()
            .col_expr(column, value)
            .col_expr(threads::Column::UpdatedAt, Expr::value(Utc::now()))
            .filter(threads::Column::Id.eq(id.0))
            .exec(&self.db)
            .await?;
        if updated.rows_affected == 0 {
            bail!("no thread {id}");
        }
        Ok(())
    }
}

/// A restore or interrupted setup can leave files ahead of the database. Renaming a working
/// folder would break any linked Git worktree in it. Skip its number without inspecting the
/// agent's files, even if the checkout is incomplete or was renamed.
fn next_thread_id(data_dir: &Path, mut last: i64) -> anyhow::Result<ThreadId> {
    fn entry(path: &Path) -> anyhow::Result<Option<std::fs::Metadata>> {
        match path.symlink_metadata() {
            Ok(metadata) => Ok(Some(metadata)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("cannot inspect {}", path.display())),
        }
    }

    loop {
        last = last.checked_add(1).context("no thread numbers left")?;
        let id = ThreadId(last);
        let work = thread_dirs(data_dir, id).work;
        let dir = work.parent().context("a thread's directory has a parent")?;
        let Some(metadata) = entry(dir)? else {
            return Ok(id);
        };
        if !metadata.is_dir() || entry(&work)?.is_some() {
            tracing::warn!(
                "keeping {} in place and skipping thread {id}",
                dir.display()
            );
            continue;
        }
        move_aside_leftover(dir, id)?;
        return Ok(id);
    }
}

/// A leftover home may hold an earlier agent's transcripts. Never let a new agent see them.
fn move_aside_leftover(dir: &Path, id: ThreadId) -> anyhow::Result<()> {
    let aside = dir.with_file_name(format!(
        "{id}.old-{}",
        Utc::now().format("%Y%m%dT%H%M%S%.6fZ")
    ));
    std::fs::rename(dir, &aside).with_context(|| {
        format!(
            "cannot move {} aside for the new thread {id}",
            dir.display()
        )
    })?;
    tracing::warn!(
        "{} was left by an earlier thread {id}: moved to {} for the new one",
        dir.display(),
        aside.display()
    );
    Ok(())
}

/// Creates the main thread's stream and row in one transaction when they are missing.
pub(crate) async fn ensure_main(db: &DatabaseConnection, provider: &str) -> anyhow::Result<()> {
    let transaction = fronde_db::begin_write(db).await?;
    if streams::Entity::find_by_id(TOPIC)
        .one(&transaction)
        .await?
        .is_none()
    {
        streams::Entity::insert(new_stream(TOPIC, &new_log_id()))
            .exec(&transaction)
            .await?;
    }
    let main = threads::Entity::find_by_id(ThreadId::MAIN.0)
        .one(&transaction)
        .await?;
    if main.is_none() {
        let now = Utc::now();
        threads::Entity::insert(threads::ActiveModel {
            id: Set(ThreadId::MAIN.0),
            topic: Set(TOPIC.into()),
            title: Set(MAIN_TITLE.into()),
            parent_id: Set(None),
            depth: Set(0),
            owner: Set(OWNER.into()),
            started_by: Set(StartedBy::User.stored()),
            provider: Set(provider.into()),
            model: Set(None),
            session_id: Set(None),
            client_request_id: Set(None),
            created_at: Set(now),
            updated_at: Set(now),
            archived_at: Set(None),
            pinned: Set(false),
            snoozed_until: Set(None),
            settled_at: Set(None),
            unread_marked_at: Set(None),
            account: Set(None),
            team_workspace: Set(None),
        })
        .exec(&transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Thread `id`'s model, `None` for the agent's default.
pub(crate) async fn model(db: &DatabaseConnection, id: ThreadId) -> anyhow::Result<Option<String>> {
    Ok(threads::Entity::find_by_id(id.0)
        .one(db)
        .await?
        .with_context(|| format!("no thread {id}"))?
        .model)
}

/// The product's name of provider `id`, which a thread's configuration names.
fn product_name(id: &'static str) -> &'static str {
    Provider::named(id).map_or(id, |provider| provider.name)
}

/// Where the models an agent offered are kept, for choosing one before it starts: the key-value
/// table's scope `provider/<id>`, key `models`.
fn models_key(provider: &str) -> (String, &'static str) {
    (format!("provider/{provider}"), "models")
}

/// Remembers the models the agent of `provider` offered at its last start.
pub(crate) async fn cache_models(
    db: &DatabaseConnection,
    provider: &str,
    models: &[Model],
) -> anyhow::Result<()> {
    let (scope, key) = models_key(provider);
    fronde_db::kv::set(db, &scope, key, serde_json::to_vec(models)?, None).await?;
    Ok(())
}

/// The models the agent of `provider` offered at its last start; empty when none was seen.
pub(crate) async fn cached_models(
    db: &DatabaseConnection,
    provider: &str,
) -> anyhow::Result<Vec<Model>> {
    let (scope, key) = models_key(provider);
    match fronde_db::kv::get(db, &scope, key).await? {
        Some(value) => Ok(serde_json::from_slice(&value)?),
        None => Ok(Vec::new()),
    }
}

/// Thread `id`'s agent session id.
pub(crate) async fn session_id(
    db: &DatabaseConnection,
    id: ThreadId,
) -> anyhow::Result<Option<String>> {
    Ok(threads::Entity::find_by_id(id.0)
        .one(db)
        .await?
        .with_context(|| format!("no thread {id}"))?
        .session_id)
}

pub(crate) async fn set_session_id<C: ConnectionTrait>(
    db: &C,
    id: ThreadId,
    session: &str,
) -> anyhow::Result<()> {
    let updated = threads::Entity::update_many()
        .col_expr(threads::Column::SessionId, Expr::value(session.to_owned()))
        .col_expr(threads::Column::UpdatedAt, Expr::value(Utc::now()))
        .filter(threads::Column::Id.eq(id.0))
        .exec(db)
        .await?;
    if updated.rows_affected == 0 {
        bail!("no thread {id}");
    }
    Ok(())
}

/// When the stream `topic`'s newest entry was written, and how its last turn ended, reading from
/// its newest entry back to the last turn's start or end.
async fn read_tail(db: &DatabaseConnection, topic: &str) -> anyhow::Result<Tail> {
    let mut pages = stream_entries::Entity::find()
        .filter(stream_entries::Column::Topic.eq(topic))
        .order_by_desc(stream_entries::Column::Seq)
        .paginate(db, SCAN_PAGE);
    let mut at = None;
    while let Some(rows) = pages.fetch_and_next().await? {
        for row in rows {
            at.get_or_insert(row.at);
            let event: Event = serde_json::from_value(row.event)
                .with_context(|| format!("entry {} of {topic} is not readable", row.seq))?;
            match event {
                Event::TurnEnded { outcome } => {
                    return Ok(Tail {
                        outcome: Some(outcome),
                        at,
                    });
                }
                Event::User { .. } => return Ok(Tail { outcome: None, at }),
                _ => {}
            }
        }
    }
    Ok(Tail { outcome: None, at })
}

/// Whether the stream `topic` ends in a turn a stop left open, or holds late answers of the
/// owner's that no message gave yet, reading from its newest entry back to its last message.
/// A late answer is logged during a turn and given by the next message, logged as soon as
/// that turn ends: one after the last message is waiting, unless an archive dropped it since.
async fn left_waiting(db: &DatabaseConnection, topic: &str) -> anyhow::Result<bool> {
    let mut pages = stream_entries::Entity::find()
        .filter(stream_entries::Column::Topic.eq(topic))
        .order_by_desc(stream_entries::Column::Seq)
        .paginate(db, SCAN_PAGE);
    let mut ended = false;
    let mut dropped = false;
    while let Some(rows) = pages.fetch_and_next().await? {
        for row in rows {
            let event: Event = serde_json::from_value(row.event)
                .with_context(|| format!("entry {} of {topic} is not readable", row.seq))?;
            match event {
                Event::LateAnswer { .. } if !dropped => return Ok(true),
                Event::LateDropped { .. } => dropped = true,
                Event::User { .. } => return Ok(!ended),
                Event::TurnEnded { .. } => ended = true,
                _ => {}
            }
        }
    }
    Ok(false)
}

/// Requests are shown in the stream of the thread they were asked in.
#[async_trait]
impl Journal for Threads {
    async fn redactor(&self, caller: &Caller) -> Redactor {
        let assistant = match caller {
            Caller::Thread(thread) => self.open.lock().await.get(thread).cloned(),
            _ => None,
        };
        let needles = assistant
            .and_then(|assistant| assistant.needles())
            .unwrap_or_else(|| {
                let mut node = Needles::default();
                node.collect(&[], &self.spec.held);
                node
            });
        Box::new(move |text| needles.redact(text))
    }

    async fn announce(
        &self,
        topic: &str,
        id: RequestId,
        card: &Card,
        caller: &Caller,
    ) -> anyhow::Result<u64> {
        let Some(assistant) = self.by_topic(topic).await? else {
            bail!("no stream {topic:?} to show request {id} in");
        };
        let seq = assistant.announce(id, card, caller).await;
        self.changes.notify();
        seq
    }

    async fn close(
        &self,
        topic: &str,
        id: RequestId,
        outcome: &Outcome,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        let Some(assistant) = self.by_topic(topic).await? else {
            bail!("no stream {topic:?} to close request {id} in");
        };
        let closed = assistant.close(id, outcome, by).await;
        self.changes.notify();
        closed
    }

    async fn proposal_failed(&self, topic: &str, id: RequestId) -> anyhow::Result<()> {
        let Some(assistant) = self.by_topic(topic).await? else {
            bail!("no stream {topic:?} to show the failure of proposal {id} in");
        };
        assistant.append(Event::Notice {
            text: format!("La proposition n°{id} n’a pas pu être appliquée. Vérifie le fichier et soumets une nouvelle proposition."),
        }).await;
        Ok(())
    }

    /// The answer goes to the agent of the thread that asked, in that thread's stream only.
    async fn answered_late(
        &self,
        thread: ThreadId,
        topic: &str,
        answer: LateAnswer,
    ) -> anyhow::Result<()> {
        let Some(assistant) = self.assistant(thread).await? else {
            bail!(
                "no thread {thread} to give the late answer of request {} to",
                answer.request
            );
        };
        anyhow::ensure!(
            assistant.topic() == topic,
            "request {} was asked by thread {thread} in another stream, {topic:?}",
            answer.request
        );
        assistant.answer_late(answer).await;
        Ok(())
    }

    /// A card of a scheduled run outlives the schedule's wait limit, so that the scheduler ends
    /// the run and says what is missing.
    async fn minimum_wait(&self, topic: &str) -> anyhow::Result<Option<Duration>> {
        let scheduled = match self.id_of_topic(topic).await? {
            Some(id) => self.schedule_run(id).await?.is_some(),
            None => false,
        };
        Ok(scheduled.then(|| {
            self.limits()
                .schedule_wait
                .saturating_add(SCHEDULE_CARD_MARGIN)
        }))
    }
}
