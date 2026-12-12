//! The `user_*` tools: ask the user, through a card in the chat, and wait for the answer.

use crate::config::is_valid_name;
use crate::origin::Origin;
use crate::source::Tool;
use crate::threads::{ThreadControl, ThreadError};
use crate::tools::{CallContext, ToolOutput, typed_tool_with_context};
// Card texts stay short enough for a phone, and a card small enough for the chat's messages:
// the caps the requests enforce on every card.
use fronde_protocol::request::{
    MAX_DESCRIPTION, MAX_HEADER, MAX_LABEL, MAX_PLACEHOLDER, MAX_PREVIEW, MAX_QUESTION, MAX_REASON,
    MAX_SECRET_LABEL, MAX_URL,
};
use fronde_protocol::{
    Card, ChoiceAnswer, ChoiceOption, Field, FieldValue, Keep, Remember, Response,
};
use fronde_requests::{Ask, Caller, HeldSecret, Requests, Resolution, Reused, Saved, Waiter};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

/// How long `user_ask` waits by default: 10 minutes.
pub const DEFAULT_TIMEOUT_MS: u64 = 600_000;
const MIN_TIMEOUT_MS: u64 = 1_000;
const MAX_TIMEOUT_MS: u64 = 3_600_000;
const MAX_QUESTIONS: usize = 4;
const MIN_OPTIONS: usize = 2;
const MAX_OPTIONS: usize = 4;
const MAX_CLIENT_REQUEST_ID: usize = 128;
/// The longest name an outside client may show on a card.
const MAX_CLIENT_NAME: usize = 40;
/// Names an outside client may not take: a card headed with them would pass for Fronde's own.
const RESERVED_CLIENT_NAMES: [&str; 2] = ["fronde", "assistant"];

const SECRET_DESCRIPTION: &str = "Ask the user for one secret (password, token, key) in a private card and wait. The value never reaches you. The user picks how long it lasts: you get a secret_ref for this conversation (one use within 1 h, or reusable for 24 h), or, with remember, maybe the name it is stored under (30 days or forever). To type it in a web page with browser_type, give origin. One secret per call; never ask for a secret in chat or in user_ask. Blocks up to timeout_ms (default 10 min).";

const DESCRIPTION: &str = "Ask the user 1 to 4 multiple-choice questions and wait for the answers. Use when a choice is theirs, not to confirm what you can decide. Recommended option first, with recommended: true. The user can always answer in their own words. Never ask for a password or key here. Blocks up to timeout_ms (default 10 min).";

#[derive(Deserialize, JsonSchema)]
struct AskArgs {
    /// 1 to 4 questions, shown together on one card.
    questions: Vec<QuestionArg>,
    /// How long to wait for the answers, in milliseconds: 1000 to 3600000 (default 600000).
    timeout_ms: Option<u64>,
    /// Give the same value, with the same questions, when retrying this call in the same turn,
    /// so the user sees one card, not two. A new question needs a new value.
    client_request_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct QuestionArg {
    /// The full question, on one line, at most 300 characters.
    question: String,
    /// A short chip shown above the question, at most 12 characters, such as "Appli".
    header: String,
    /// Several options may be picked.
    #[serde(default)]
    multi_select: bool,
    /// 2 to 4 options.
    options: Vec<OptionArg>,
}

#[derive(Deserialize, JsonSchema)]
struct OptionArg {
    /// What the user picks, a few words (at most 60 characters).
    label: String,
    /// What picking it means, at most 200 characters.
    description: String,
    /// Text shown in monospace while the option is picked: a sample, a layout, a diff (at most
    /// 4000 characters).
    preview: Option<String>,
    /// The option you advise; at most one, and first.
    #[serde(default)]
    recommended: bool,
}

#[derive(Deserialize, JsonSchema)]
struct SecretArgs {
    /// What to type, a few words (at most 60 characters), such as "Mot de passe Nextcloud".
    label: String,
    /// Why you need it, one sentence (at most 300 characters).
    reason: String,
    /// A hint shown in the empty box (at most 60 characters), such as "xxxx-xxxx-xxxx".
    placeholder: Option<String>,
    /// The sign-in or setup page where the user finds or makes the secret: an https:// address,
    /// shown as a button.
    url: Option<String>,
    /// The origin of the page where browser_type is to type the secret, scheme://host[:port],
    /// such as "https://bank.example": over https, or http to this machine. The card shows it,
    /// and the secret_ref works on it only. With remember, leave it out or give the same.
    origin: Option<String>,
    /// Lets the owner keep the secret, for 30 days or for good, sealed, sent only to this
    /// origin, under this name; a component can then use it as a { stored = "name" }
    /// credential. Leave it out for a secret needed in this conversation only.
    remember: Option<RememberArg>,
    /// How long to wait for the answer, in milliseconds: 1000 to 3600000 (default 600000).
    timeout_ms: Option<u64>,
    /// Give the same value, with the same arguments, when retrying this call in the same turn,
    /// so the user sees one card, not two. A new secret needs a new value.
    client_request_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct RememberArg {
    /// The name to store it under: lower-case letters, digits and _, starting with a letter, at
    /// most 64 characters, such as "nextcloud_password".
    name: String,
    /// The only origin it may be sent to, scheme://host[:port], such as
    /// "https://cloud.example.com": over https, or http to this machine.
    origin: String,
}

/// Where the `user_*` tools ask: the requests, and the threads that show a thread's card during
/// its turn.
#[derive(Clone)]
pub(crate) struct Asking {
    pub(crate) requests: Arc<Requests>,
    pub(crate) threads: Option<Arc<dyn ThreadControl>>,
}

/// Why a card was not shown.
pub(crate) enum NotShown {
    /// The `client_request_id` names another request still pending.
    Reused(anyhow::Error),
    /// The calling thread's turn ended, or is ending: a card shown now would outlive it.
    TurnOver,
    /// The threads refused it, saying why, for the agent: a secret asked in a turn a
    /// sub-agent's result started.
    Refused(String),
    /// Something broke; logged here.
    Failed,
}

impl Asking {
    /// Wait for the owner's decision on a single change. No approval survives the call.
    pub(crate) async fn approve_change(
        &self,
        context: &CallContext,
        tool: &str,
        message: String,
        submit: &str,
    ) -> Result<fronde_protocol::RequestId, ToolOutput> {
        check_asker(&context.caller).map_err(ToolOutput::error)?;
        if matches!(context.caller, Caller::Thread(_)) && context.turn.is_none() {
            return Err(ToolOutput::error("ask for approval during an active turn"));
        }
        let card = Card::Form {
            message,
            fields: Vec::new(),
            submit: Some(submit.into()),
            truncated: false,
            replaced: false,
            during: Vec::new(),
            url: None,
            body: None,
        };
        card.check().map_err(ToolOutput::error)?;
        let ask = Ask {
            topic: context.topic.clone(),
            turn: context.turn,
            caller: context.caller.clone(),
            client_request_id: None,
            card,
            admin_only: true,
            timeout: Duration::from_secs(600),
            tied: true,
            secret_fields: false,
            proposal: None,
        };
        let waiter = self.open(tool, context, ask).await.map_err(|error| {
            ToolOutput::error(match error {
                NotShown::Refused(message) => message,
                NotShown::TurnOver => "ask again during an active turn".into(),
                NotShown::Reused(_) | NotShown::Failed => {
                    "the approval card could not open; try again from the chat".into()
                }
            })
        })?;
        let id = waiter.id();
        let resolution = tokio::select! {
            biased;
            resolution = waiter.wait() => resolution,
            () = context.cancelled.cancelled() => {
                if let Err(error) = self.requests.cancel(id).await {
                    tracing::error!("cannot cancel {tool} approval {id}: {error:#}");
                }
                Resolution::Cancelled
            }
        };
        let status = match resolution {
            Resolution::Answered(Response::Form { .. }) => return Ok(id),
            Resolution::Declined => "declined",
            Resolution::Expired => "expired",
            _ => "cancelled",
        };
        Err(ToolOutput::ok(json!({"status": status})))
    }

    /// Opens `ask` and shows its card. A thread's card tied to its turn goes through `threads`,
    /// which show it while that turn still runs, so that the turn's end cancels it before its own
    /// end is logged; the turn the call came in may have ended since. Any other card (an outside
    /// client's, or one without threads to end a turn) is asked directly.
    pub(crate) async fn open(
        &self,
        what: &str,
        context: &CallContext,
        ask: Ask,
    ) -> Result<Waiter, NotShown> {
        let asked = match (&context.caller, context.turn, &self.threads) {
            (Caller::Thread(thread), Some(_), Some(threads)) => {
                match threads.ask(*thread, ask).await {
                    Ok(Some(waiter)) => Ok(waiter),
                    Ok(None) => return Err(NotShown::TurnOver),
                    Err(ThreadError::Failed(error)) => Err(error),
                    Err(ThreadError::NoSuchThread) => {
                        Err(anyhow::anyhow!("the calling thread is unknown"))
                    }
                    Err(ThreadError::Refused(message)) => return Err(NotShown::Refused(message)),
                }
            }
            _ => self.requests.ask(ask).await,
        };
        asked.map_err(|error| {
            if error.is::<Reused>() {
                NotShown::Reused(error)
            } else if error.is::<HeldSecret>() {
                NotShown::Refused(error.to_string())
            } else {
                tracing::error!("{what} cannot open its request: {error:#}");
                NotShown::Failed
            }
        })
    }
}

/// The `user_*` tools, asking through `requests`; `user_secret` only when `requests` keeps
/// secrets. With `threads`, a thread's card is shown while the turn it was asked in runs, and
/// refused once that turn is over.
pub fn user_tools(requests: Arc<Requests>, threads: Option<Arc<dyn ThreadControl>>) -> Vec<Tool> {
    let secrets = requests.secrets().is_some();
    let asking = Asking { requests, threads };
    let ask = typed_tool_with_context("user_ask", DESCRIPTION, false, {
        let asking = asking.clone();
        move |context: CallContext, args: AskArgs| {
            let asking = asking.clone();
            async move { user_ask(&asking, context, args).await }
        }
    });
    let mut tools = vec![ask];
    if secrets {
        tools.push(typed_tool_with_context(
            "user_secret",
            SECRET_DESCRIPTION,
            false,
            move |context: CallContext, args: SecretArgs| {
                let asking = asking.clone();
                async move { user_secret(&asking, context, args).await }
            },
        ));
    }
    tools
}

/// Waits for the request's end; `None` when the caller gives the call up first. A thread's card
/// then stays open, late: its answer goes to that thread's agent as a message. An outside
/// client's is cancelled: nothing can bring it a late answer, and the card must not stay open
/// for an answer nobody reads.
async fn wait(requests: &Requests, context: &CallContext, waiter: Waiter) -> Option<Resolution> {
    let id = waiter.id();
    tokio::select! {
        resolution = waiter.wait() => Some(resolution),
        () = context.cancelled.cancelled() => {
            if matches!(context.caller, Caller::Thread(_)) {
                tracing::info!("the call that asked request {id} was cut: its answer will come as a message");
                return None;
            }
            if let Err(error) = requests.cancel(id).await {
                tracing::error!("cannot cancel request {id}: {error:#}");
            }
            Some(Resolution::Cancelled)
        }
    }
}

/// What a thread's call that was cut returns: nobody reads it, but it says what happens.
fn given_up() -> ToolOutput {
    ToolOutput::ok(json!({"status": "pending"})).with_next(
        "The call was cut before the answer came; the card stays open, and its answer will come to you as a message.",
    )
}

async fn user_secret(asking: &Asking, context: CallContext, args: SecretArgs) -> ToolOutput {
    let requests = &asking.requests;
    if let Err(message) = check_asker(&context.caller) {
        return ToolOutput::error(message);
    }
    let (mut card, timeout) = match check_secret(&args) {
        Ok(checked) => checked,
        Err(message) => return ToolOutput::error(message),
    };
    if let Card::Secret {
        remember: Some(remember),
        ..
    } = &mut card
    {
        // A provider account's sign-in is stored by `fronde secret set` alone.
        if requests.reserved(&remember.name, &remember.origin) {
            return ToolOutput::error(format!(
                "remember {:?} for {} is a provider account's sign-in, which no card keeps; ask without remember, or pick another name for another origin",
                remember.name, remember.origin
            ));
        }
        match requests.stored_origin(&remember.name).await {
            // Which origin holds it is the owner's business: the asker learns only that the
            // name is taken.
            Ok(Some(other)) if other != remember.origin => {
                return ToolOutput::error(format!(
                    "remember.name {:?} is already used; pick another name",
                    remember.name
                ));
            }
            // The card tells the owner that keeping it replaces the secret stored there.
            Ok(stored) => remember.replaces = stored.is_some(),
            Err(error) => {
                tracing::error!("user_secret cannot read the stored secrets: {error:#}");
                return ToolOutput::error(
                    "the stored secrets cannot be read; ask again without remember",
                );
            }
        }
    }
    let origin = match &card {
        Card::Secret { origin, .. } => origin.clone(),
        _ => None,
    };
    let ask = Ask {
        topic: context.topic.clone(),
        turn: context.turn,
        caller: context.caller.clone(),
        client_request_id: args.client_request_id,
        card,
        admin_only: false,
        timeout,
        // A question or secret outlives the call: a late answer reaches the thread's agent.
        tied: false,
        secret_fields: false,
        proposal: None,
    };
    let waiter = match asking.open("user_secret", &context, ask).await {
        Ok(waiter) => waiter,
        Err(NotShown::Reused(error)) => {
            return ToolOutput::error(format!(
                "{error}; give a new client_request_id for a new secret, or retry with exactly the same arguments"
            ));
        }
        Err(NotShown::Refused(message)) => return ToolOutput::error(message),
        Err(NotShown::TurnOver) => {
            return ToolOutput::error(
                "the card was not shown: your turn ended before it could be; if you still need this secret, ask for it again with user_secret in a later turn, never in chat",
            );
        }
        Err(NotShown::Failed) => {
            return ToolOutput::error(
                "the card could not be shown to the user; say in your reply that you need this secret, and never ask for it in chat",
            );
        }
    };
    let Some(resolution) = wait(requests, &context, waiter).await else {
        return given_up();
    };
    match resolution {
        Resolution::Saved(saved) => saved_secret(saved, origin.as_deref()),
        Resolution::Answered(_) | Resolution::Proposal(_) => {
            ToolOutput::error("the answer is not a secret; ask again with user_secret")
        }
        Resolution::Declined => ToolOutput::ok(json!({"status": "declined"}))
            .with_next("The user declined to give it; do not ask again this turn."),
        Resolution::Expired => ToolOutput::ok(json!({"status": "expired"})).with_next(
            "No answer in time; go on without it if you can, or say what you need in your reply.",
        ),
        Resolution::Cancelled => ToolOutput::ok(json!({"status": "cancelled"}))
            .with_next("The request was cancelled; stop and wait for the user's next message."),
    }
}

/// What the asker gets for a secret that was kept: its lifetime, and where it is, never what it
/// is.
fn saved_secret(saved: Saved, typed_on: Option<&str>) -> ToolOutput {
    let lifetime = match saved.keep() {
        Keep::Conversation => "1h",
        Keep::Day => "24h",
        Keep::Month => "30d",
        Keep::Always => "forever",
    };
    match saved {
        Saved::Conversation {
            secret_ref,
            expires_at,
            single_use,
        } => {
            let uses = if single_use { "once" } else { "more than once" };
            ToolOutput::ok(json!({
                "status": "saved",
                "lifetime": lifetime,
                "single_use": single_use,
                "secret_ref": secret_ref,
                "expires_at": expires_at,
            }))
            .with_next(format!(
                "Kept for this conversation only, usable {uses} until expires_at. {} For a component's credential, ask again with remember so the owner can store it.",
                match typed_on {
                    Some(origin) => format!(
                        "Pass secret_ref to browser_type to type it into a password field on {origin} without reading it."
                    ),
                    None => "It names no origin, so browser_type cannot type it: to type it in a page, ask again with user_secret and origin.".into(),
                }
            ))
        }
        Saved::Stored {
            name,
            origin,
            expires_at,
        } => {
            let mut next = format!(
                "Stored for {origin} only. A component sends it there when its [[sources.credentials]] entry for {origin} names it as {{ stored = \"{name}\" }}; the owner edits the configuration."
            );
            if expires_at.is_some() {
                next.push_str(
                    " It stops working at expires_at: ask again with user_secret and remember then.",
                );
            }
            ToolOutput::ok(json!({
                "status": "saved",
                "lifetime": lifetime,
                "single_use": false,
                "stored": name,
                "origin": origin,
                "expires_at": expires_at,
            }))
            .with_next(next)
        }
    }
}

/// The secret card the arguments describe, or what to fix in them.
fn check_secret(args: &SecretArgs) -> Result<(Card, Duration), String> {
    let timeout = check_timeout(args.timeout_ms)?;
    check_client_request_id(args.client_request_id.as_deref())?;
    let label = args.label.trim();
    if label.is_empty() {
        return Err(
            "label is empty; say what to type in a few words, such as \"Mot de passe Nextcloud\""
                .into(),
        );
    }
    check_text(
        "label",
        label,
        MAX_SECRET_LABEL,
        false,
        "and put the details in reason",
    )?;
    let reason = args.reason.trim();
    if reason.is_empty() {
        return Err("reason is empty; say in one sentence why you need the secret".into());
    }
    check_text("reason", reason, MAX_REASON, false, "one sentence at most")?;
    let placeholder = args
        .placeholder
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if let Some(placeholder) = placeholder {
        check_text(
            "placeholder",
            placeholder,
            MAX_PLACEHOLDER,
            false,
            "a short hint",
        )?;
    }
    let url = args.url.as_deref().map(check_url).transpose()?;
    let remember = args.remember.as_ref().map(check_remember).transpose()?;
    let origin = args
        .origin
        .as_deref()
        .map(|origin| check_origin("origin", origin))
        .transpose()?;
    if let (Some(origin), Some(remember)) = (&origin, &remember)
        && *origin != remember.origin
    {
        return Err(format!(
            "origin {origin} and remember.origin {} differ; one card asks for one origin: give the same, or leave origin out",
            remember.origin
        ));
    }
    let card = Card::Secret {
        label: label.to_owned(),
        reason: reason.to_owned(),
        placeholder: placeholder.map(str::to_owned),
        url,
        origin: origin.or_else(|| remember.as_ref().map(|remember| remember.origin.clone())),
        remember,
    };
    Ok((card, timeout))
}

/// A sign-in or setup page the card may link to: https, with a host, and no user name or
/// password before it, which would make the button's host read as another. Normalised.
fn check_url(url: &str) -> Result<String, String> {
    let url = url.trim();
    check_text("url", url, MAX_URL, false, "give the page's address alone")?;
    let parsed = url::Url::parse(url).map_err(|error| {
        format!("url {url:?} is not a URL ({error}); give a full https:// address, or leave it out")
    })?;
    if parsed.scheme() != "https" {
        return Err(format!(
            "url must be an https:// address, not {}:; give the sign-in or setup page over https, or leave it out",
            parsed.scheme()
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "url must not carry a user name or password before its host; give the page's address alone"
                .into(),
        );
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("url has no host; give a full https:// address, or leave it out".into());
    }
    Ok(parsed.to_string())
}

/// Where the card may offer to keep the secret: a valid name, and an origin that may carry it,
/// canonical.
fn check_remember(remember: &RememberArg) -> Result<Remember, String> {
    if !is_valid_name(&remember.name) {
        return Err(format!(
            "remember.name {:?} is not allowed; use lower-case letters, digits and _, starting with a letter, at most 64 characters, such as \"nextcloud_password\"",
            remember.name
        ));
    }
    Ok(Remember {
        name: remember.name.clone(),
        origin: check_origin("remember.origin", &remember.origin)?,
        replaces: false,
    })
}

/// An origin that may carry a secret, canonical, or what to fix in the argument `what`.
fn check_origin(what: &str, origin: &str) -> Result<String, String> {
    let origin = Origin::parse(origin.trim()).map_err(|error| {
        format!(
            "{what}: {error:#}; give scheme://host[:port], such as \"https://cloud.example.com\""
        )
    })?;
    if !origin.carries_credentials() {
        return Err(format!(
            "{what} {origin} is plain http to another machine, where a secret would cross the network readable; use its https:// origin"
        ));
    }
    Ok(origin.to_string())
}

pub(crate) fn check_timeout(timeout_ms: Option<u64>) -> Result<Duration, String> {
    let timeout_ms = timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
        return Err(format!(
            "timeout_ms {timeout_ms} is out of range; give {MIN_TIMEOUT_MS} to {MAX_TIMEOUT_MS}, or leave it out for {DEFAULT_TIMEOUT_MS}"
        ));
    }
    Ok(Duration::from_millis(timeout_ms))
}

fn check_client_request_id(id: Option<&str>) -> Result<(), String> {
    if let Some(id) = id
        && (id.is_empty() || id.chars().count() > MAX_CLIENT_REQUEST_ID)
    {
        return Err(format!(
            "client_request_id must have 1 to {MAX_CLIENT_REQUEST_ID} characters; leave it out if you do not retry"
        ));
    }
    Ok(())
}

async fn user_ask(asking: &Asking, context: CallContext, args: AskArgs) -> ToolOutput {
    let requests = &asking.requests;
    if let Err(message) = check_asker(&context.caller) {
        return ToolOutput::error(message);
    }
    let (card, timeout) = match check(&args) {
        Ok(checked) => checked,
        Err(message) => return ToolOutput::error(message),
    };
    let questions: Vec<String> = args.questions.into_iter().map(|q| q.question).collect();
    let ask = Ask {
        topic: context.topic.clone(),
        turn: context.turn,
        caller: context.caller.clone(),
        client_request_id: args.client_request_id,
        card,
        admin_only: false,
        timeout,
        // A question or secret outlives the call: a late answer reaches the thread's agent.
        tied: false,
        secret_fields: false,
        proposal: None,
    };
    let waiter = match asking.open("user_ask", &context, ask).await {
        Ok(waiter) => waiter,
        Err(NotShown::Reused(error)) => {
            return ToolOutput::error(format!(
                "{error}; give a new client_request_id for a new question, or retry with exactly the same questions"
            ));
        }
        Err(NotShown::Refused(message)) => return ToolOutput::error(message),
        Err(NotShown::TurnOver) => {
            return ToolOutput::error(
                "the question was not shown: your turn ended before it could be; ask it again in a later turn if you still need the answer",
            );
        }
        Err(NotShown::Failed) => {
            return ToolOutput::error(
                "the question could not be shown to the user; ask it in your reply instead",
            );
        }
    };
    let Some(resolution) = wait(requests, &context, waiter).await else {
        return given_up();
    };
    match resolution {
        Resolution::Answered(Response::Form { values }) => {
            let answers: Vec<Value> = questions
                .iter()
                .enumerate()
                .map(|(index, question)| {
                    // `check` let only a choice's answer through for a choice.
                    let answer = match values.get(&key(index)) {
                        Some(FieldValue::Choice(answer)) => answer.clone(),
                        _ => ChoiceAnswer::default(),
                    };
                    json!({
                        "question": question,
                        "selected": answer.selected,
                        "other": answer.other.map(|other| other.trim().to_owned()),
                        "note": answer.note.map(|note| note.trim().to_owned()).filter(|note| !note.is_empty()),
                    })
                })
                .collect();
            ToolOutput::ok(json!({"status": "answered", "answers": answers}))
        }
        Resolution::Answered(_) | Resolution::Saved(_) | Resolution::Proposal(_) => {
            ToolOutput::error("the answer does not fit the question; ask it in your reply instead")
        }
        Resolution::Declined => ToolOutput::ok(json!({"status": "declined"}))
            .with_next("The user declined to answer; do not ask again this turn."),
        Resolution::Expired => ToolOutput::ok(json!({"status": "expired"}))
            .with_next("No answer in time; go on without it if you can, or ask in your reply."),
        Resolution::Cancelled => ToolOutput::ok(json!({"status": "cancelled"}))
            .with_next("The question was cancelled; stop and wait for the user's next message."),
    }
}

/// An outside client asks under the name it chose: one the card can show without passing for
/// Fronde, or what to fix.
pub(crate) fn check_asker(caller: &Caller) -> Result<(), String> {
    let Caller::Mcp(name) = caller else {
        return Ok(());
    };
    let fix = format!(
        "connect with a clientInfo.name of 1 to {MAX_CLIENT_NAME} characters, without control characters, other than \"Fronde\" or \"assistant\", such as \"Codex\""
    );
    let length = name.chars().count();
    if length > MAX_CLIENT_NAME {
        return Err(format!(
            "your MCP client's name has {length} characters, too long for the card; {fix}"
        ));
    }
    if let Some(control) = control_char(name, false) {
        return Err(format!(
            "your MCP client's name contains the control character {control}; {fix}"
        ));
    }
    if RESERVED_CLIENT_NAMES
        .iter()
        .any(|reserved| name.trim().eq_ignore_ascii_case(reserved))
    {
        return Err(format!(
            "your MCP client's name {name:?} is Fronde's own, and a card must not pass for Fronde; {fix}"
        ));
    }
    Ok(())
}

/// The first control character of `text`, as `U+XXXX`; line breaks and tabs are allowed when
/// `multiline`. Any character a card never shows as it is counts (format, invisible,
/// bidirectional, separator, unassigned): it can make a name or a label read as another.
fn control_char(text: &str, multiline: bool) -> Option<String> {
    fronde_protocol::text::first_hidden(text, multiline).map(|c| format!("U+{:04X}", u32::from(c)))
}

/// What to fix in one text of the card: too long, or holding a control character.
fn check_text(
    what: &str,
    text: &str,
    max: usize,
    multiline: bool,
    shorten: &str,
) -> Result<(), String> {
    let length = text.chars().count();
    if length > max {
        return Err(format!(
            "{what} has {length} characters; use at most {max}, {shorten}"
        ));
    }
    if let Some(control) = control_char(text, multiline) {
        let allowed = if multiline {
            "only line breaks and tabs are allowed"
        } else {
            "write it on one line, as plain text"
        };
        return Err(format!(
            "{what} contains the control character {control}; remove it ({allowed})"
        ));
    }
    Ok(())
}

fn key(index: usize) -> String {
    format!("q{}", index + 1)
}

/// The card the arguments describe, or what to fix in them.
fn check(args: &AskArgs) -> Result<(Card, Duration), String> {
    let count = args.questions.len();
    if !(1..=MAX_QUESTIONS).contains(&count) {
        return Err(format!(
            "questions has {count} items; give 1 to {MAX_QUESTIONS}, and ask more in a later call"
        ));
    }
    let timeout = check_timeout(args.timeout_ms)?;
    check_client_request_id(args.client_request_id.as_deref())?;
    let mut fields = Vec::with_capacity(count);
    for (index, q) in args.questions.iter().enumerate() {
        let n = index + 1;
        if q.question.trim().is_empty() {
            return Err(format!(
                "question {n}: question is empty; write the full question"
            ));
        }
        check_text(
            &format!("question {n}: question"),
            q.question.trim(),
            MAX_QUESTION,
            false,
            "and put the details in the options' descriptions",
        )?;
        if let Some(earlier) = args.questions[..index]
            .iter()
            .position(|other| other.question.trim() == q.question.trim())
        {
            return Err(format!(
                "question {n} repeats question {}; ask each question once",
                earlier + 1
            ));
        }
        let header = q.header.trim();
        let length = header.chars().count();
        if length == 0 {
            return Err(format!(
                "question {n}: header is empty; give a chip of at most {MAX_HEADER} characters, such as \"Appli\""
            ));
        }
        if length > MAX_HEADER {
            return Err(format!(
                "question {n}: header {header:?} has {length} characters; use at most {MAX_HEADER}, such as \"Fournisseurs\""
            ));
        }
        check_text(
            &format!("question {n}: header"),
            header,
            MAX_HEADER,
            false,
            "such as \"Fournisseurs\"",
        )?;
        let options = q.options.len();
        if !(MIN_OPTIONS..=MAX_OPTIONS).contains(&options) {
            return Err(format!(
                "question {n} has {options} options; give {MIN_OPTIONS} to {MAX_OPTIONS} (the user can always answer in their own words)"
            ));
        }
        let mut labels = HashSet::new();
        for (index, option) in q.options.iter().enumerate() {
            let label = option.label.trim();
            if label.is_empty() {
                return Err(format!(
                    "question {n}, option {}: label is empty; give a few words",
                    index + 1
                ));
            }
            let option_n = format!("question {n}, option {}", index + 1);
            check_text(
                &format!("{option_n}: label"),
                label,
                MAX_LABEL,
                false,
                "and put the details in description",
            )?;
            check_text(
                &format!("{option_n}: description"),
                option.description.trim(),
                MAX_DESCRIPTION,
                false,
                "a sentence at most",
            )?;
            if let Some(preview) = &option.preview {
                check_text(
                    &format!("{option_n}: preview"),
                    preview,
                    MAX_PREVIEW,
                    true,
                    "and show only the part that matters",
                )?;
            }
            if !labels.insert(label) {
                return Err(format!(
                    "question {n}: label {label:?} appears twice; make each option's label unique"
                ));
            }
            if option.recommended && index > 0 {
                return Err(format!(
                    "question {n}: option {} {label:?} is recommended but not first; put the one recommended option first",
                    index + 1
                ));
            }
        }
        fields.push(Field::Choice {
            key: key(index),
            header: Some(header.to_owned()),
            question: q.question.trim().to_owned(),
            options: q
                .options
                .iter()
                .map(|option| ChoiceOption {
                    label: option.label.trim().to_owned(),
                    description: Some(option.description.trim().to_owned())
                        .filter(|text| !text.is_empty()),
                    preview: option
                        .preview
                        .clone()
                        .filter(|text| !text.trim().is_empty()),
                    recommended: option.recommended,
                })
                .collect(),
            multi: q.multi_select,
            other: true,
            required: true,
            note: true,
            default: None,
        });
    }
    let card = Card::Form {
        message: String::new(),
        fields,
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: None,
    };
    Ok((card, timeout))
}
