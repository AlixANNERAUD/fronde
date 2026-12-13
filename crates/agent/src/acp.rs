//! ACP client: starts the agent, opens Fronde's session and runs prompt turns.

use crate::confine::Confine;
use crate::provider::{ANTIGRAVITY_COMMAND, HubHeader, Provider, SessionMeta};
use crate::redact::{Held, Needles};
use crate::scope::ScopeStop;
use crate::steps::{Steps, finished, merge};
use crate::usage::{Capture, UsageBook};
use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    CancelNotification, ClientCapabilities, ContentBlock, CreateElicitationRequest,
    CreateElicitationResponse, ElicitationAction, ElicitationCapabilities,
    ElicitationFormCapabilities, ElicitationMode, ElicitationScope, HttpHeader, Implementation,
    InitializeRequest, McpServer, McpServerHttp, NewSessionRequest, PermissionOption,
    PromptRequest, RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    ResumeSessionRequest, SessionCapabilities, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOptions, SessionId, SessionNotification,
    SessionUpdate, SetSessionConfigOptionRequest, SetSessionModeRequest, StopReason, SystemPrompt,
    SystemPromptMode, ToolCallUpdate, ToolCallUpdateFields,
};
use agent_client_protocol::{
    AcpAgent, AcpAgentConfig, Agent, Client, ConnectTo, ErrorCode, is_incoming_transport_closed,
};
use anyhow::{Context, anyhow, bail};
use fronde_protocol::{ThreadId, ToolDetail};
use secrecy::{ExposeSecret, SecretString};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinError;
use tokio_util::sync::CancellationToken;

pub use crate::provider::ASK_USER_QUESTION;

#[cfg(all(test, feature = "testing"))]
mod effort;

/// The variable that carries the hub token to the shell client. Providers that expand MCP
/// headers also read the token from this variable.
pub const HUB_TOKEN_VAR: &str = "FRONDE_HUB_TOKEN";

/// After startup EOF, let the ACP driver finish its bounded wait for the exit status and stderr.
const START_DIAGNOSTIC_WAIT: Duration = Duration::from_secs(3);

/// The agent's Claude sign-in token, its account's `oauth_token`: read again at each start, so
/// that a token changed in its file or store applies at the next one.
pub type OauthToken = Arc<
    dyn Fn() -> futures::future::BoxFuture<'static, anyhow::Result<SecretString>> + Send + Sync,
>;

/// An [`OauthToken`] from an async function.
pub fn oauth_token<F, Fut>(read: F) -> OauthToken
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = anyhow::Result<SecretString>> + Send + 'static,
{
    Arc::new(move || Box::pin(read()))
}

/// An account's token is a stored secret that is not stored yet: the account is not connected.
/// An [`OauthToken`] fails with it, which the caller may tell apart from a token that does not
/// read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInMissing {
    /// The account whose token it is.
    pub account: String,
    /// The stored secret's name.
    pub stored: String,
    /// The origin it is to be stored for.
    pub origin: String,
    /// When the secret expired, if it was stored and did.
    pub expired: Option<chrono::DateTime<chrono::Utc>>,
}

impl fmt::Display for SignInMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            account,
            stored,
            origin,
            expired,
        } = self;
        let why = match expired {
            Some(at) => format!(
                "the secret {stored} expired on {}",
                at.format("%Y-%m-%d %H:%M:%S UTC")
            ),
            None => format!("no secret named {stored} is stored"),
        };
        let value = if origin == CLAUDE_ORIGIN {
            "`claude setup-token`'s output"
        } else {
            "the key"
        };
        write!(
            f,
            "the account {account} is not connected: {why}; store it with {value} on standard \
             input: `fronde secret set {stored} --origin {origin} --config <your fronde.toml>`"
        )
    }
}

impl std::error::Error for SignInMissing {}

/// Claude's API, whose tokens `claude setup-token` prints (`fronde_hub::config::CLAUDE_ORIGIN`).
const CLAUDE_ORIGIN: &str = "https://api.anthropic.com";

/// The account's agent has no model provider to run on: an OpenCode account that connects
/// none. No agent starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoModelProvider {
    pub account: String,
}

impl fmt::Display for NoModelProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the account {} connects no model provider: add one on the settings page, or in \
             [accounts.{}] api_keys or sign_in",
            self.account, self.account
        )
    }
}

impl std::error::Error for NoModelProvider {}

/// No account is configured for the thread's provider: no agent starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoAccount {
    pub provider: String,
}

impl fmt::Display for NoAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "no {} account is configured: no agent starts; add one in [accounts]",
            self.provider
        )
    }
}

impl std::error::Error for NoAccount {}

/// How to start the agent and what its session gets.
#[derive(Clone)]
pub struct AgentSpec {
    /// The thread the agent works for: its scope unit names it.
    pub thread: ThreadId,
    /// What sets the agent's provider apart: its session's `_meta`, mode, sign-in variable and
    /// permission rules.
    pub provider: &'static Provider,
    pub command: Vec<String>,
    pub env: Vec<(String, String)>,
    /// The agent's working directory.
    pub cwd: PathBuf,
    /// The sandbox grants read access to the working directory for a review.
    pub read_only_workspace: bool,
    /// The agent's `HOME`, its `tmp` the agent's `TMPDIR`, which its sandbox lets it write.
    pub home: PathBuf,
    /// Directories its sandbox lets it write besides its thread's two: its account's Codex
    /// home, where Codex keeps the sign-in it refreshes.
    pub write: Vec<PathBuf>,
    /// Directories its sandbox lets it read besides: the files sent to its thread.
    pub read: Vec<PathBuf>,
    pub hub_url: String,
    /// The agent process's own hub token: a [`Threads`](crate::threads::Threads) thread's agent
    /// gets a fresh one at each start, which dies with the process.
    pub hub_token: SecretString,
    /// Given to the agent in its provider's sign-in variable (`CLAUDE_CODE_OAUTH_TOKEN`) when
    /// set.
    pub oauth_token: Option<OauthToken>,
    /// More secrets for the agent's environment, each in its variable, read at each start: an
    /// OpenCode account's API keys.
    pub secret_env: Vec<(String, OauthToken)>,
    pub system_prompt: String,
    /// Where the provider's usage readings go, read with its
    /// [`UsageSource`](crate::usage::UsageSource): the server's one book. `None` drops them.
    pub usage: Option<Arc<UsageBook>>,
    /// The subscription account the agent signs in with, which its readings are kept under
    /// ([`Threads::account`](crate::threads::Threads::account)); `None` when its thread has
    /// none (no agent starts): its readings, if any, are dropped.
    pub account: Option<String>,
    /// The secrets that Fronde holds, kept out of what the log shows of the agent's tool calls
    /// and thinking, beside the tokens given to this agent.
    pub held: Held,
}

impl fmt::Debug for AgentSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentSpec")
            .field("thread", &self.thread)
            .field("provider", &self.provider.id)
            .field("command", &self.command)
            .field("env", &self.env)
            .field("cwd", &self.cwd)
            .field("home", &self.home)
            .field("write", &self.write)
            .field("read", &self.read)
            .field("hub_url", &self.hub_url)
            .field("hub_token", &"[REDACTED]")
            .field(
                "oauth_token",
                &self.oauth_token.as_ref().map(|_| "[REDACTED]"),
            )
            // Their names only.
            .field(
                "secret_env",
                &self
                    .secret_env
                    .iter()
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>(),
            )
            .field("system_prompt", &self.system_prompt)
            .field("usage", &self.usage)
            .field("account", &self.account)
            .field("held", &self.held)
            .finish()
    }
}

/// What the agent does during a turn.
#[derive(Debug, PartialEq, Eq)]
pub enum AgentEvent {
    Text(String),
    /// A chunk of the model's thinking; `truncated` when the turn's cap cut it.
    Thought {
        text: String,
        truncated: bool,
    },
    ToolStarted {
        id: String,
        title: String,
        detail: ToolDetail,
    },
    /// More is known of a running call.
    ToolUpdated {
        id: String,
        title: String,
        detail: ToolDetail,
    },
    ToolFinished {
        id: String,
        ok: bool,
        title: String,
        detail: ToolDetail,
    },
    /// The agent asks to use a tool and waits for [`PermissionAsk::reply`].
    Permission(Box<PermissionAsk>),
    /// The agent asks the user to fill a form (Claude's `AskUserQuestion`, say) and waits for
    /// [`ElicitationAsk::reply`].
    Elicitation(Box<ElicitationAsk>),
}

/// A permission request from the agent.
#[derive(Debug, PartialEq, Eq)]
pub struct PermissionAsk {
    /// The tool call, as the agent last described it: what its earlier updates said, with what
    /// the request says over it.
    pub tool_call: ToolCallUpdateFields,
    pub options: Vec<PermissionOption>,
    pub reply: Arc<Reply>,
}

/// A form the agent asks the user to fill, in form mode: other modes never get this far.
#[derive(Debug)]
pub struct ElicitationAsk {
    pub request: CreateElicitationRequest,
    pub reply: Arc<Reply<CreateElicitationResponse>>,
    /// What the card of the form must not show.
    pub(crate) needles: Needles,
}

/// Two asks are equal only if they are the same.
impl PartialEq for ElicitationAsk {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.reply, &other.reply)
    }
}

impl Eq for ElicitationAsk {}

/// What the agent gets for a request nobody answers: the turn was stopped or ended, the request
/// was dropped.
pub trait Unanswered {
    fn unanswered() -> Self;
}

impl Unanswered for RequestPermissionOutcome {
    fn unanswered() -> Self {
        Self::Cancelled
    }
}

impl Unanswered for CreateElicitationResponse {
    fn unanswered() -> Self {
        Self::new(ElicitationAction::Cancel)
    }
}

/// Where the answer to a request of the agent's (a permission, an elicitation) goes: the first
/// answer is the one the agent gets. Dropped unanswered, the agent gets a cancel
/// ([`Unanswered`]); so does a request still open when its turn is stopped or ends.
pub struct Reply<T = RequestPermissionOutcome> {
    sender: Mutex<Option<oneshot::Sender<T>>>,
    answered: CancellationToken,
}

impl<T> Reply<T> {
    /// A reply, and where the agent's side receives its answer.
    pub fn new() -> (Arc<Self>, oneshot::Receiver<T>) {
        let (sender, receiver) = oneshot::channel();
        let reply = Self {
            sender: Mutex::new(Some(sender)),
            answered: CancellationToken::new(),
        };
        (Arc::new(reply), receiver)
    }

    /// Answers the agent; false if it was already answered.
    pub fn send(&self, outcome: T) -> bool {
        let sender = lock(&self.sender).take();
        // The agent may already have given up on the request: answered all the same.
        let sent = sender.is_some_and(|sender| {
            let _ = sender.send(outcome);
            true
        });
        self.answered.cancel();
        sent
    }

    pub fn is_answered(&self) -> bool {
        self.answered.is_cancelled()
    }

    /// Resolves once the agent got an answer, from whichever side: a card that outlives it
    /// must close.
    pub async fn answered(&self) {
        self.answered.cancelled().await;
    }
}

impl<T> fmt::Debug for Reply<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply")
            .field("answered", &self.is_answered())
            .finish()
    }
}

/// Two replies are equal only if they are the same.
impl<T> PartialEq for Reply<T> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl<T> Eq for Reply<T> {}

/// A reply the turn's end or a cancel closes, whatever it answers.
trait Open: Send + Sync {
    fn close(&self);
    fn is_answered(&self) -> bool;
}

impl<T: Unanswered + Send> Open for Reply<T> {
    fn close(&self) {
        self.send(T::unanswered());
    }

    fn is_answered(&self) -> bool {
        Reply::is_answered(self)
    }
}

/// Why a turn ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    Done,
    Cancelled,
    Refused,
    Limit,
}

/// What went wrong with the agent, as far as its owner can do something about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The agent's program is not installed.
    NotInstalled,
    /// The agent is not signed in to its model provider.
    SignedOut,
    Other,
}

impl Failure {
    pub fn of(error: &anyhow::Error) -> Self {
        if error.chain().any(|cause| cause.is::<NotInstalled>()) {
            Self::NotInstalled
        } else if error.chain().any(|cause| {
            cause
                .downcast_ref::<agent_client_protocol::Error>()
                .is_some_and(|error| error.code == ErrorCode::AUTH_REQUIRED)
        }) {
            Self::SignedOut
        } else {
            Self::Other
        }
    }
}

/// The agent's program is neither a path to an executable nor found on the `PATH`.
#[derive(Debug)]
struct NotInstalled(String);

impl std::fmt::Display for NotInstalled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 == ANTIGRAVITY_COMMAND {
            return f.write_str(
                "cannot find agy on PATH; run `mise run agent-antigravity` and add its installation directory to the agent's PATH",
            );
        }
        write!(
            f,
            "cannot start the agent: {} is not installed or not on PATH; run `mise run agent` in the Fronde checkout and start Fronde with `mise exec -- fronde serve …`, or set [agent] command to the adapter's full path",
            self.0
        )
    }
}

impl std::error::Error for NotInstalled {}

/// Whether `program` names an executable, looked up on the agent's `PATH` when it has no
/// directory.
pub fn installed(program: &str, env: &[(String, String)]) -> bool {
    let program = Path::new(program);
    if program.components().count() > 1 {
        return executable(program);
    }
    let path = env
        .iter()
        .rev()
        .find(|(name, _)| name == "PATH")
        .map(|(_, value)| OsString::from(value))
        .or_else(|| std::env::var_os("PATH"));
    path.is_some_and(|path| std::env::split_paths(&path).any(|dir| executable(&dir.join(program))))
}

pub(crate) fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

/// One ACP session with the agent. Dropping it closes the connection and stops a spawned agent.
pub struct AgentClient {
    connection: ConnectionTo<Agent>,
    session_id: SessionId,
    permissions: Arc<Permissions>,
    /// The session's config options, as the agent last gave them.
    config: Arc<Mutex<Vec<SessionConfigOption>>>,
    /// Where the provider's usage readings go.
    usage: Capture,
    /// What the turn adds to the log, and the values that no error of the agent may show.
    steps: Arc<Steps>,
    /// Weak: the channel closes when the connection ends, whoever still holds the client.
    events: mpsc::WeakUnboundedSender<AgentEvent>,
    /// The agent takes images in a prompt, as its `initialize` answer says.
    images: bool,
    // The connection task runs until this sender is dropped.
    _stop: oneshot::Sender<()>,
    // Then the agent's scope, if it has one, is stopped.
    _scope: Option<ScopeStop>,
}

impl AgentClient {
    /// Start the agent process, inheriting Fronde's environment, and open a session (resumed
    /// when possible). Unconfined: for tests.
    #[cfg(feature = "testing")]
    pub async fn spawn(
        spec: &AgentSpec,
        resume: Option<String>,
        events: mpsc::UnboundedSender<AgentEvent>,
    ) -> anyhow::Result<Self> {
        Self::spawn_with(spec, None, resume, events).await
    }

    /// Start the agent through `fronde __confine`, which gives it only the environment and the
    /// files the policy allows, and open a session (resumed when possible).
    pub async fn spawn_confined(
        spec: &AgentSpec,
        confine: &Confine,
        resume: Option<String>,
        events: mpsc::UnboundedSender<AgentEvent>,
    ) -> anyhow::Result<Self> {
        Self::spawn_with(spec, Some(confine), resume, events).await
    }

    async fn spawn_with(
        spec: &AgentSpec,
        confine: Option<&Confine>,
        resume: Option<String>,
        events: mpsc::UnboundedSender<AgentEvent>,
    ) -> anyhow::Result<Self> {
        let command = spec.command.join(" ");
        let (program, args) = spec
            .command
            .split_first()
            .context("the agent command is empty; set it to claude-agent-acp")?;
        // The ACP crate reports a failed spawn without its cause: look for the program first.
        if !installed(program, &spec.env) {
            return Err(NotInstalled(program.clone()).into());
        }
        // The hub token goes in the environment and, for literal headers, over ACP.
        let token = spec.hub_token.expose_secret();
        let header = spec.provider.hub_header.value(HUB_TOKEN_VAR, token);
        let mut secrets = vec![(HUB_TOKEN_VAR.to_owned(), token.to_owned())];
        let mut sign_in_token = None;
        if let Some(read) = &spec.oauth_token {
            let var = spec.provider.sign_in_env.with_context(|| {
                format!(
                    "[agent] oauth_token: the provider {} takes no sign-in token",
                    spec.provider.id
                )
            })?;
            let token = read().await.context("[agent] oauth_token")?;
            secrets.push((var.to_owned(), token.expose_secret().to_owned()));
            sign_in_token = Some(token);
        }
        let mut given = Vec::new();
        for (var, read) in &spec.secret_env {
            let value = read()
                .await
                .with_context(|| format!("cannot read the secret for {var}"))?;
            secrets.push((var.clone(), value.expose_secret().to_owned()));
            given.push(value);
        }
        // Any local user can reach a loopback port: the agent's own server asks for this.
        if let Some(var) = spec.provider.server_password_env {
            let password = crate::tokens::random_hex()?;
            given.push(password.clone().into());
            secrets.push((var.to_owned(), password));
        }
        let mut scope = None;
        let mut usage = Capture::of(spec);
        let config = match confine {
            None => AcpAgentConfig::new(program)
                .args(args.iter().cloned())
                .envs(spec.env.iter().cloned().chain(secrets)),
            Some(confine) => {
                let confine = confine.ready().await;
                usage.set_confinement(spec, &confine);
                let helper = confine.command_with(spec, secrets)?;
                if let (Some(unit), Some(run)) = (helper.unit, &confine.scope) {
                    tracing::info!(
                        "agent limits: {}, in the systemd scope {unit} under {}",
                        run.limits.describe(),
                        crate::scope::SLICE
                    );
                    scope = Some(ScopeStop {
                        ctl: run.ctl(),
                        unit,
                    });
                }
                AcpAgentConfig::new(helper.program)
                    .args(helper.args)
                    .envs(helper.env)
            }
        };
        let steps = Steps::new(spec.hub_token.clone(), sign_in_token, spec.held.clone());
        let steps = Arc::new(steps.also_given(given));
        let connection = Connection::start(AcpAgent::new(config), events, steps.clone(), usage)
            .await
            .map_err(|error| redact_anyhow(error, &steps.needles()))
            .with_context(|| format!("cannot start the agent ({command})"))?;
        let mut client = connection
            .open_session(spec, header, resume)
            .await
            .map_err(|error| redact_anyhow(error, &steps.needles()))?;
        client._scope = scope;
        Ok(client)
    }

    /// Open a session (resumed when possible) with an agent reached through `transport`.
    pub async fn connect(
        transport: impl ConnectTo<Client> + 'static,
        spec: &AgentSpec,
        resume: Option<String>,
        events: mpsc::UnboundedSender<AgentEvent>,
    ) -> anyhow::Result<Self> {
        // An in-process agent cannot expand the spawned process's environment.
        let header_kind = match spec.provider.hub_header {
            HubHeader::Expanded => HubHeader::Literal,
            header => header,
        };
        let token = spec.hub_token.expose_secret();
        let header = header_kind.value(HUB_TOKEN_VAR, token);
        let steps = Arc::new(Steps::new(spec.hub_token.clone(), None, spec.held.clone()));
        Connection::start(transport, events, steps.clone(), Capture::of(spec))
            .await
            .map_err(|error| redact_anyhow(error, &steps.needles()))?
            .open_session(spec, header, resume)
            .await
            .map_err(|error| redact_anyhow(error, &steps.needles()))
    }

    pub fn session_id(&self) -> &str {
        &self.session_id.0
    }

    /// The session's config options (ACP v1), as the agent gave them when the session opened or
    /// last changed them.
    pub fn config_options(&self) -> Vec<SessionConfigOption> {
        lock(&self.config).clone()
    }

    /// The models the agent offers: the values of its config option of category `model`. Empty
    /// when it offers no choice.
    pub fn models(&self) -> Vec<Model> {
        model_option(&lock(&self.config))
            .map(|(_, _, models)| models)
            .unwrap_or_default()
    }

    /// The model the session reports as current and lists among its choices.
    pub(crate) fn current_model(&self) -> Option<String> {
        let (_, model, offered) = model_option(&lock(&self.config))?;
        offered
            .iter()
            .any(|entry| entry.id == model)
            .then_some(model)
    }

    /// Chooses the session's model with `session/set_config_option`. A model the agent does not
    /// offer is refused here, with the ones it does; so is any model when it offers no choice.
    pub async fn set_model(&self, model: &str) -> anyhow::Result<()> {
        let (option, _, models) =
            model_option(&lock(&self.config)).context("this agent offers no choice of model")?;
        if !models.iter().any(|known| known.id == model) {
            let ids: Vec<&str> = models.iter().map(|known| known.id.as_str()).collect();
            bail!("unknown model {model:?}; choose one of: {}", ids.join(", "));
        }
        let request =
            SetSessionConfigOptionRequest::new(self.session_id.clone(), option.clone(), model);
        let response = self
            .connection
            .send_request(request)
            .block_task()
            .await
            .map_err(|error| redact_acp_error(error, &self.steps.needles()))
            .with_context(|| format!("the agent refused the model {model:?}"))?;
        let confirmed = response.config_options.iter().any(|entry| {
            entry.id.0.as_ref() == option.as_str()
                && entry.category == Some(SessionConfigOptionCategory::Model)
                && matches!(&entry.kind, SessionConfigKind::Select(select) if select.current_value.0.as_ref() == model)
        });
        *lock(&self.config) = response.config_options;
        if !confirmed {
            bail!("the agent did not confirm the requested model");
        }
        Ok(())
    }

    /// Whether a prompt may carry images.
    pub fn accepts_images(&self) -> bool {
        self.images
    }

    /// Run one turn; events stream to the sender given at connection until it returns. A turn
    /// the agent refuses for a usage limit fails with [`RateLimited`](crate::usage::RateLimited),
    /// the reading it carries recorded.
    pub async fn prompt(&self, text: &str) -> anyhow::Result<TurnEnd> {
        self.prompt_with(text, Vec::new()).await
    }

    /// [`AgentClient::prompt`], with `more` blocks after the text, such as the files of a
    /// message. An empty text with other blocks is left out: providers refuse an empty block.
    pub async fn prompt_with(
        &self,
        text: &str,
        more: Vec<ContentBlock>,
    ) -> anyhow::Result<TurnEnd> {
        let text = (!text.is_empty() || more.is_empty()).then(|| ContentBlock::from(text));
        let blocks = text.into_iter().chain(more).collect();
        let request = PromptRequest::new(self.session_id.clone(), blocks);
        // A cancel that came after the previous turn ended is not about this one.
        self.permissions.end_turn();
        self.steps.start_turn();
        let response = self
            .connection
            .send_request(request)
            .block_task()
            .await
            .map_err(|error| redact_acp_error(error, &self.steps.needles()));
        self.permissions.end_turn();
        self.flush_held_back();
        self.usage.prompt_finished();
        let response = match response {
            Ok(response) => response,
            // Not chained to the agent's error, whose data holds the whole reading.
            Err(error) => match self.usage.error(&error) {
                Some(limited) => return Err(limited.into()),
                None => return Err(anyhow::Error::from(error).context("the agent failed the turn")),
            },
        };
        Ok(match response.stop_reason {
            StopReason::Cancelled => TurnEnd::Cancelled,
            StopReason::Refusal => TurnEnd::Refused,
            StopReason::MaxTokens | StopReason::MaxTurnRequests => TurnEnd::Limit,
            _ => TurnEnd::Done,
        })
    }

    /// What this session's agent may not show: see [`Steps::needles`].
    pub(crate) fn needles(&self) -> Needles {
        self.steps.needles()
    }

    /// Sends the ends of the turn's thinking and reply, held back while they could still grow
    /// into a secret. For a turn that ended, or that is given up.
    pub fn flush_held_back(&self) {
        if let Some(events) = self.events.upgrade() {
            for event in self.steps.end_turn() {
                let _ = events.send(event);
            }
        }
    }

    /// Ask the agent to stop the current turn; pending and later requests of the turn
    /// (permissions, elicitations) are cancelled.
    pub fn cancel(&self) -> anyhow::Result<()> {
        self.permissions.cancel();
        self.connection
            .send_notification(CancelNotification::new(self.session_id.clone()))
            .map_err(|error| redact_acp_error(error, &self.steps.needles()))
            .context("cannot reach the agent to cancel the turn")?;
        Ok(())
    }
}

/// The ACP side of the agent's requests: the tool calls permission requests are about, and the
/// turn's requests (permissions, elicitations) not answered yet, which a cancel or the end of
/// the turn cancels. The answer itself comes from whoever handles [`AgentEvent::Permission`] and
/// [`AgentEvent::Elicitation`].
struct Permissions {
    state: Mutex<PermissionState>,
}

#[derive(Default)]
struct PermissionState {
    /// Set from `cancel` until the turn ends: requests crossing the cancel on the wire are
    /// refused at once. Cleared again when the next turn starts.
    cancelling: bool,
    /// Weak, so that a request dropped unanswered is cancelled at once.
    open: Vec<Weak<dyn Open>>,
    /// The turn's tool calls not finished yet, as their updates described them, by id: a
    /// permission request carries only part of its tool call.
    tools: HashMap<String, ToolCallUpdateFields>,
    /// Fronde's session, once open: a form for any other is not Fronde's to show.
    session: Option<SessionId>,
}

impl Permissions {
    fn new() -> Self {
        Self {
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, PermissionState> {
        lock(&self.state)
    }

    /// Remembers what a tool call update says of its call.
    fn track(&self, update: &SessionUpdate) {
        let update = match update {
            SessionUpdate::ToolCall(call) => ToolCallUpdate::from(call.clone()),
            SessionUpdate::ToolCallUpdate(update) => update.clone(),
            _ => return,
        };
        let mut state = self.state();
        let id = update.tool_call_id.0.to_string();
        if finished(update.fields.status).is_some() {
            state.tools.remove(&id);
            return;
        }
        merge(state.tools.entry(id).or_default(), update.fields);
    }

    /// The request as the assistant handles it, and where its answer arrives; `None` when the
    /// turn is being cancelled.
    fn ask(
        &self,
        request: RequestPermissionRequest,
    ) -> Option<(PermissionAsk, oneshot::Receiver<RequestPermissionOutcome>)> {
        let mut state = self.state();
        if state.cancelling {
            return None;
        }
        let id = request.tool_call.tool_call_id.0.to_string();
        let mut tool_call = state.tools.get(&id).cloned().unwrap_or_default();
        merge(&mut tool_call, request.tool_call.fields);
        let (reply, answer) = Reply::new();
        open(&mut state, &reply);
        let ask = PermissionAsk {
            tool_call,
            options: request.options,
            reply,
        };
        Some((ask, answer))
    }

    /// A reply for an elicitation of `scope`, and where its answer arrives; `None` when the
    /// turn is being cancelled, or when the form is not for Fronde's session.
    fn elicit(
        &self,
        scope: &ElicitationScope,
    ) -> Option<(
        Arc<Reply<CreateElicitationResponse>>,
        oneshot::Receiver<CreateElicitationResponse>,
    )> {
        let mut state = self.state();
        let ours = match scope {
            ElicitationScope::Session(scope) => state.session.as_ref() == Some(&scope.session_id),
            _ => false,
        };
        if !ours {
            tracing::warn!("the agent sent a form for another session than Fronde's: cancelled");
            return None;
        }
        if state.cancelling {
            return None;
        }
        let (reply, answer) = Reply::new();
        open(&mut state, &reply);
        Some((reply, answer))
    }

    fn cancel(&self) {
        let mut state = self.state();
        state.cancelling = true;
        close_open(&mut state);
    }

    fn end_turn(&self) {
        let mut state = self.state();
        state.cancelling = false;
        state.tools.clear();
        close_open(&mut state);
    }
}

/// Keeps `reply` among the turn's open ones, forgetting those answered or dropped.
fn open<T: Unanswered + Send + 'static>(state: &mut PermissionState, reply: &Arc<Reply<T>>) {
    state
        .open
        .retain(|open| open.upgrade().is_some_and(|open| !open.is_answered()));
    let reply: Arc<dyn Open> = reply.clone();
    state.open.push(Arc::downgrade(&reply));
}

fn close_open(state: &mut PermissionState) {
    for reply in state.open.drain(..).filter_map(|reply| reply.upgrade()) {
        reply.close();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An initialized connection without a session yet.
struct Connection {
    connection: ConnectionTo<Agent>,
    capabilities: SessionCapabilities,
    images: bool,
    permissions: Arc<Permissions>,
    config: Arc<Mutex<Vec<SessionConfigOption>>>,
    usage: Capture,
    steps: Arc<Steps>,
    events: mpsc::WeakUnboundedSender<AgentEvent>,
    stop: oneshot::Sender<()>,
}

impl Connection {
    async fn start(
        transport: impl ConnectTo<Client> + 'static,
        events: mpsc::UnboundedSender<AgentEvent>,
        steps: Arc<Steps>,
        usage: Capture,
    ) -> anyhow::Result<Self> {
        let sender = events.downgrade();
        let permissions = Arc::new(Permissions::new());
        let config = Arc::new(Mutex::new(Vec::new()));
        let builder = Client
            .v1()
            .on_receive_notification(
                {
                    let (permissions, events) = (permissions.clone(), events.clone());
                    let (config, usage) = (config.clone(), usage.clone());
                    let steps = steps.clone();
                    async move |notification: SessionNotification, _cx| {
                        permissions.track(&notification.update);
                        match &notification.update {
                            SessionUpdate::ConfigOptionUpdate(update) => {
                                *lock(&config) = update.config_options.clone();
                            }
                            // Recorded here, in order: the book only takes a lock to compare,
                            // its writes run on a task of their own.
                            SessionUpdate::UsageUpdate(update) => usage.update(update),
                            _ => {}
                        }
                        for event in steps.events(notification.update) {
                            // A closed receiver only means nobody is listening any more.
                            let _ = events.send(event);
                        }
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                {
                    let (permissions, events) = (permissions.clone(), events.clone());
                    let steps = steps.clone();
                    async move |request: RequestPermissionRequest, responder, cx| {
                        let Some((mut ask, answer)) = permissions.ask(request) else {
                            return responder.respond(RequestPermissionResponse::new(
                                RequestPermissionOutcome::Cancelled,
                            ));
                        };
                        // The card goes to the log and the page.
                        let needles = steps.needles();
                        needles.redact_call(&mut ask.tool_call, &mut ask.options);
                        let renamed = needles.rename_options(&mut ask.options);
                        // Sent in order with the agent's updates, so that the card follows the
                        // tool call it is about. Nobody listening drops the reply: cancelled.
                        let _ = events.send(AgentEvent::Permission(Box::new(ask)));
                        // Waiting for the human inside the handler would block the dispatch
                        // loop, and with it every other message from the agent.
                        cx.spawn(async move {
                            let mut outcome =
                                answer.await.unwrap_or(RequestPermissionOutcome::Cancelled);
                            // The agent knows its own ids only.
                            if let RequestPermissionOutcome::Selected(selected) = &mut outcome
                                && let Some(id) = renamed.get(&selected.option_id)
                            {
                                selected.option_id = id.clone();
                            }
                            responder.respond(RequestPermissionResponse::new(outcome))
                        })
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                {
                    let permissions = permissions.clone();
                    let steps = steps.clone();
                    async move |request: CreateElicitationRequest, responder, cx| {
                        let cancel = CreateElicitationResponse::unanswered;
                        // Fronde shows forms only, and says so: a URL or another mode the agent
                        // sends anyway is cancelled, the user never saw it.
                        if !matches!(request.mode, ElicitationMode::Form(_)) {
                            tracing::warn!(
                                "the agent sent an elicitation that is not a form: cancelled"
                            );
                            return responder.respond(cancel());
                        }
                        let Some((reply, answer)) = permissions.elicit(request.scope()) else {
                            return responder.respond(cancel());
                        };
                        // The agent withdraws a request with `$/cancel_request`, as the Claude
                        // adapter does when its tool call is aborted.
                        let withdrawn = responder.cancellation();
                        let ask = ElicitationAsk {
                            request,
                            reply: reply.clone(),
                            needles: steps.needles(),
                        };
                        // Weak, so that a request dropped unanswered is cancelled at once.
                        let reply = Arc::downgrade(&reply);
                        let _ = events.send(AgentEvent::Elicitation(Box::new(ask)));
                        cx.spawn(async move {
                            let response = tokio::select! {
                                answer = answer => answer.unwrap_or_else(|_| cancel()),
                                () = withdrawn.cancelled() => {
                                    // The card closes; a later answer goes nowhere.
                                    if let Some(reply) = reply.upgrade() {
                                        reply.send(cancel());
                                    }
                                    cancel()
                                }
                            };
                            responder.respond(response)
                        })
                    }
                },
                agent_client_protocol::on_receive_request!(),
            );

        let (connected, connection) = oneshot::channel();
        let (stop, stopped) = oneshot::channel::<()>();
        let task_steps = steps.clone();
        let mut task = tokio::spawn(async move {
            let result = builder
                .connect_with(transport, async move |cx| {
                    let _ = connected.send(cx.clone());
                    // Until Fronde lets the agent go, or the agent's output ends (it exited):
                    // the connection then ends, and with it the session and its hub token. A
                    // clean end of input alone would not end it.
                    tokio::select! {
                        _ = stopped => {}
                        () = cx.incoming_closed() => {}
                    }
                    Ok(())
                })
                .await
                .map_err(|error| redact_acp_error(error, &task_steps.needles()));
            if let Err(error) = &result {
                tracing::warn!("the agent connection ended: {error}");
            }
            result
        });

        let initialize = async {
            let connection = connection.await.context("the agent connection closed")?;
            let response = connection
                .send_request(
                    InitializeRequest::new(ProtocolVersion::V1)
                        .client_info(Implementation::new("fronde", env!("CARGO_PKG_VERSION")))
                        .client_capabilities(client_capabilities()),
                )
                .block_task()
                .await
                .map_err(|error| redact_acp_error(error, &steps.needles()))?;
            anyhow::Ok((connection, response))
        };
        // Polling the task first reports why the connection ended (a missing program, say)
        // rather than the request it failed.
        let initialized = tokio::select! {
            biased;
            ended = &mut task => return Err(connection_end_error(ended)),
            initialized = initialize => initialized,
        };
        let (connection, response) = match initialized {
            Err(error)
                if error
                    .downcast_ref::<agent_client_protocol::Error>()
                    .is_some_and(is_incoming_transport_closed) =>
            {
                // A failed request can see EOF before the driver has the process error. The
                // task already redacts that error. Keep the EOF when no diagnostic arrives.
                return Err(
                    match tokio::time::timeout(START_DIAGNOSTIC_WAIT, &mut task).await {
                        Ok(Ok(Ok(()))) | Err(_) => error,
                        Ok(ended) => connection_end_error(ended),
                    },
                );
            }
            result => result?,
        };
        Ok(Self {
            connection,
            capabilities: response.agent_capabilities.session_capabilities,
            images: response.agent_capabilities.prompt_capabilities.image,
            permissions,
            config,
            usage,
            steps,
            events: sender,
            stop,
        })
    }

    /// `authorization`: the value of the session's MCP header towards the hub; `None` declares
    /// no hub in the session.
    async fn open_session(
        self,
        spec: &AgentSpec,
        authorization: Option<String>,
        resume: Option<String>,
    ) -> anyhow::Result<AgentClient> {
        let Self {
            connection,
            capabilities,
            images,
            permissions,
            config,
            usage,
            steps,
            events,
            stop,
        } = self;
        let hub: Vec<McpServer> = authorization
            .map(|authorization| {
                McpServer::Http(
                    McpServerHttp::new("fronde", &spec.hub_url)
                        .headers(vec![HttpHeader::new("Authorization", authorization)]),
                )
            })
            .into_iter()
            .collect();
        let system_prompt = (capabilities.system_prompt.is_some()
            && spec.provider.session_meta != SessionMeta::Antigravity
            && !spec.system_prompt.is_empty())
        .then(|| {
            SystemPrompt::new(vec![ContentBlock::from(spec.system_prompt.as_str())])
                .mode(SystemPromptMode::Append)
        });

        let meta = spec.provider.session_meta.build(&spec.system_prompt);
        let mut resumed = None;
        if let Some(id) = resume.filter(|_| capabilities.resume.is_some()) {
            let request = ResumeSessionRequest::new(id.clone(), spec.cwd.clone())
                .mcp_servers(hub.clone())
                .system_prompt(system_prompt.clone())
                .meta(meta.clone());
            match connection
                .send_request(request)
                .block_task()
                .await
                .map_err(|error| redact_acp_error(error, &steps.needles()))
            {
                Ok(response) => {
                    *lock(&config) = response.config_options.unwrap_or_default();
                    resumed = Some(SessionId::from(id));
                }
                Err(error) => {
                    tracing::warn!("cannot resume agent session {id}, starting a new one: {error}");
                }
            }
        }
        let session_id = match resumed {
            Some(id) => id,
            None => {
                let request = NewSessionRequest::new(spec.cwd.clone())
                    .mcp_servers(hub)
                    .system_prompt(system_prompt)
                    .meta(meta);
                let response = connection
                    .send_request(request)
                    .block_task()
                    .await
                    .map_err(|error| redact_acp_error(error, &steps.needles()))
                    .context("the agent refused to open a session")?;
                *lock(&config) = response.config_options.unwrap_or_default();
                response.session_id
            }
        };

        // The provider's mode: Claude's asks before acting, Codex's runs without its own sandbox.
        if let Some(mode) = spec.provider.mode_after_open {
            let request = SetSessionModeRequest::new(session_id.clone(), mode);
            connection
                .send_request(request)
                .block_task()
                .await
                .map_err(|error| redact_acp_error(error, &steps.needles()))
                .context(RequiredMode(mode))?;
        }

        permissions.state().session = Some(session_id.clone());
        Ok(AgentClient {
            connection,
            session_id,
            permissions,
            config,
            usage,
            steps,
            events,
            images,
            _stop: stop,
            _scope: None,
        })
    }
}

#[derive(Debug)]
pub(crate) struct RequiredMode(&'static str);

impl fmt::Display for RequiredMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "cannot set required session mode {}", self.0)
    }
}

/// What Fronde shows of the agent's requests besides permissions: forms. Advertising them makes
/// the Claude adapter turn `AskUserQuestion` into a form instead of disallowing it. Not URLs:
/// nothing needs one yet (an MCP server's sign-in), and the adapter forwards those only to a
/// client that advertises them.
///
/// `terminal_output` is the adapters' convention for a client that shows a command's output and
/// exit status: both then send them in a tool call's `_meta`.
fn client_capabilities() -> ClientCapabilities {
    let mut meta = serde_json::Map::new();
    meta.insert("terminal_output".into(), true.into());
    ClientCapabilities::new()
        .elicitation(ElicitationCapabilities::new().form(ElicitationFormCapabilities::new()))
        .meta(meta)
}

/// A model an agent offers, as its config option of category `model` lists it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Model {
    /// The value `set_model` takes.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The model option's id, its current value, and the values it offers.
fn model_option(options: &[SessionConfigOption]) -> Option<(String, String, Vec<Model>)> {
    options.iter().find_map(|option| {
        if option.category != Some(SessionConfigOptionCategory::Model) {
            return None;
        }
        let SessionConfigKind::Select(select) = &option.kind else {
            return None;
        };
        let values: Vec<_> = match &select.options {
            SessionConfigSelectOptions::Ungrouped(values) => values.iter().collect(),
            SessionConfigSelectOptions::Grouped(groups) => {
                groups.iter().flat_map(|group| &group.options).collect()
            }
            _ => Vec::new(),
        };
        let models = values
            .into_iter()
            .map(|value| Model {
                id: value.value.0.to_string(),
                name: value.name.clone(),
                description: value.description.clone(),
            })
            .collect();
        Some((
            option.id.0.to_string(),
            select.current_value.0.to_string(),
            models,
        ))
    })
}

fn connection_end_error(
    ended: Result<agent_client_protocol::Result<()>, JoinError>,
) -> anyhow::Error {
    match ended {
        Ok(Ok(())) => anyhow!("the agent closed the connection"),
        Ok(Err(error)) => error.into(),
        Err(error) => error.into(),
    }
}

/// The agent's error without the values that Fronde holds. The ACP crate adds the last 64 KiB
/// of a failed agent's standard error to the exit error, so this covers it too.
fn redact_acp_error(
    mut error: agent_client_protocol::Error,
    needles: &Needles,
) -> agent_client_protocol::Error {
    error.message = needles.redact(&error.message);
    if let Some(data) = &mut error.data {
        needles.redact_value(data);
    }
    error
}

fn redact_anyhow(error: anyhow::Error, needles: &Needles) -> anyhow::Error {
    let text = format!("{error:#}");
    let redacted = needles.redact(&text);
    if redacted == text {
        return error;
    }
    anyhow!("{redacted}")
}
