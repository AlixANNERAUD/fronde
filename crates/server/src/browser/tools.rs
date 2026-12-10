use super::{Browser, Connection, Failure, Setup, cookies, package::Package};
use fronde_db::secret_store::{Placed, RefError, SecretStore, parse_expiry};
use fronde_db::services::{self, AllowedOrigin, browser_cookies};
use fronde_hub::Hub;
use fronde_hub::config::is_valid_name;
use fronde_hub::origin::{Origin, is_never_allowed};
use fronde_hub::services::{A_MONTH, LifetimeChoice};
use fronde_hub::source::Native;
use fronde_hub::threads::ThreadControl;
use fronde_hub::tools::{CallContext, ToolOutput, typed_tool_with_context};
use fronde_protocol::text::{Notes, line};
use fronde_protocol::{Card, Response, ThreadId};
use fronde_requests::{Ask, Caller, Requests, Resolution, Waiter};
use reqwest::Url;
use schemars::JsonSchema;
use secrecy::ExposeSecret as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) const APPROVAL_TIME: Duration = Duration::from_secs(600);
const ACTION_TIME: Duration = Duration::from_secs(65);
const DATABASE_HINT: &str = "Check the node database and try the service command again.";

#[derive(Clone, Default)]
pub(crate) struct Cards {
    requests: Option<Arc<Requests>>,
    threads: Option<Arc<dyn ThreadControl>>,
}

impl Cards {
    pub(crate) fn new(hub: &Hub) -> Self {
        Self {
            requests: hub.requests.clone(),
            threads: hub.threads.clone(),
        }
    }

    pub(crate) async fn disconnected(
        &self,
        thread: Option<ThreadId>,
        service: &str,
        write_outcome_unknown: bool,
    ) {
        let Some(requests) = &self.requests else {
            return;
        };
        let topic = thread.map_or_else(
            || fronde_hub::mcp::TOPIC.to_owned(),
            fronde_agent::threads::topic_of,
        );
        let client_request_id = Some(format!(
            "browser-disconnected-{topic}-{service}-{write_outcome_unknown}"
        ));
        let instruction = if write_outcome_unknown {
            "Le site a peut-être appliqué cette écriture. Vérifie son état avant de renvoyer la requête."
        } else {
            "Ouvre le navigateur appairé, puis relance la requête."
        };
        let card = confirmation(
            format!("Ouvre ton navigateur pour que Fronde accède à {service}\n\n{instruction}"),
            "Compris",
        );
        let _ = requests
            .ask(Ask {
                topic,
                caller: Caller::Source("service".into()),
                turn: None,
                client_request_id,
                card,
                admin_only: false,
                timeout: APPROVAL_TIME,
                tied: false,
                secret_fields: false,
                proposal: None,
            })
            .await;
    }

    async fn open(&self, context: &CallContext, card: Card) -> Result<Waiter, ToolOutput> {
        let Some(requests) = &self.requests else {
            return Err(ToolOutput::error(
                "Enable the web interface to show the service card.",
            ));
        };
        let ask = Ask {
            topic: context.topic.clone(),
            turn: context.turn,
            caller: context.caller.clone(),
            client_request_id: None,
            card,
            admin_only: true,
            timeout: APPROVAL_TIME,
            tied: true,
            secret_fields: false,
            proposal: None,
        };
        let waiter = match (&self.threads, &context.caller, context.turn) {
            (Some(threads), Caller::Thread(thread), Some(_)) => {
                threads.ask(*thread, ask).await.ok().flatten()
            }
            (Some(_), Caller::Thread(_), None) => None,
            _ => requests.ask(ask).await.ok(),
        };
        waiter.ok_or_else(|| ToolOutput::error(
            "Open the chat in an active turn with permission to configure services, then try again."
        ))
    }

    async fn close(&self, id: u64) {
        if let Some(requests) = &self.requests {
            let _ = requests.cancel(id).await;
        }
    }
}

/// The card on which the owner chooses how long the node keeps the exported cookies; the
/// extension then asks for its own approval.
async fn ask_lifetime(
    context: &CallContext,
    cards: &Cards,
    service: &str,
    choice: &LifetimeChoice,
) -> Result<Option<Duration>, ToolOutput> {
    let mut card = confirmation(
        format!(
            "Copier les cookies de {service} vers ton nœud, pour travailler quand le navigateur est fermé. L'extension demande ensuite ton accord."
        ),
        "Continuer",
    );
    if let Card::Form { fields, .. } = &mut card {
        fields.push(choice.field());
    }
    let waiter = cards.open(context, card).await?;
    let id = waiter.id();
    let resolution = tokio::select! {
        biased;
        () = context.cancelled.cancelled() => {
            cards.close(id).await;
            Resolution::Cancelled
        }
        resolution = waiter.wait() => resolution,
    };
    match resolution {
        Resolution::Answered(Response::Form { values }) => choice
            .picked(&values)
            .ok_or_else(|| ToolOutput::error("Run the export again to open a new card.")),
        Resolution::Declined => Err(ToolOutput::error(
            "The user declined. Continue without offline access.",
        )),
        _ => Err(ToolOutput::error(
            "The card closed. Ask again if the user needs offline access.",
        )),
    }
}

fn confirmation(message: String, submit: &str) -> Card {
    Card::Form {
        message,
        body: None,
        fields: Vec::new(),
        submit: Some(submit.into()),
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Connect {
    service: String,
    start: String,
    /// Use the read-only policy for a bank.
    #[serde(default)]
    bank: bool,
    /// Paired device identifier, required if several devices are connected.
    device: Option<String>,
}

#[derive(Deserialize)]
struct SignInResult {
    tab: u64,
    #[serde(rename = "url")]
    _url: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Export {
    service: String,
    /// Paired device identifier, required if several devices are connected.
    device: Option<String>,
    /// Lifetime that the card offers first, such as 12h or 30d. The owner makes the choice.
    expires: Option<String>,
}

macro_rules! arguments {
    ($name:ident { $($fields:tt)* }) => {
        #[derive(Deserialize, Serialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        struct $name {
            /// Paired device identifier, required if several devices are connected.
            #[serde(skip_serializing)]
            device: Option<String>,
            $($fields)*
        }
    };
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RequestTab {
    /// Why you need the tab, in a few words. The user reads it.
    reason: String,
    /// Paired device identifier, required if several devices are connected.
    device: Option<String>,
}

arguments!(Tabs {});
arguments!(Open { url: String });
arguments!(Navigate {
    tab: u64,
    url: String
});
arguments!(Tab { tab: u64 });
arguments!(Snapshot {
    tab: u64,
    mode: Mode
});
arguments!(Click { tab: u64, r#ref: Option<String>, selector: Option<String> });
arguments!(Type {
    tab: u64,
    r#ref: Option<String>,
    selector: Option<String>,
    /// Plain text to type. Give either text or secret_ref, not both.
    text: Option<String>,
    /// Secret reference from user_secret (sr_...), asked with the origin of this tab. Accepted only on <input type="password">.
    secret_ref: Option<String>,
    submit: Option<bool>,
});
arguments!(Wait { tab: u64, selector: Option<String>, text: Option<String>, timeout_ms: Option<u32> });
arguments!(Download { tab: u64, url: Option<String>, r#ref: Option<String>, selector: Option<String>, timeout_ms: Option<u32> });
arguments!(Record { tab: Option<u64>, after: Option<u64>, limit: Option<u32> });

/// Whether the extension's answer proves that a `type` command changed nothing in the page. Any
/// other end (a timeout, a lost connection, `failed`) may follow the typing.
fn types_nothing(error: &Failure) -> bool {
    match error {
        Failure::OriginNotPermitted(_) => true,
        Failure::Rejected { code, .. } => matches!(
            code.as_str(),
            "no_such_element"
                | "no_such_tab"
                | "paused"
                | "invalid_request"
                | "unsupported"
                | "tab_moved"
        ),
        _ => false,
    }
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Text,
    Accessibility,
}

impl Browser {
    pub(crate) fn register(self: &Arc<Self>, hub: &Hub) {
        let _ = self.setup.set(Setup {
            requests: hub.requests.clone(),
            package: Package::new(hub.config.browser.firefox_package.clone()),
        });
        let cards = Cards::new(hub);
        let secrets = hub.secrets.clone();
        macro_rules! action {
            ($name:literal, $description:literal, $arguments:ty, $action:literal) => {{
                let browser = self.clone();
                typed_tool_with_context(
                    $name,
                    $description,
                    true,
                    move |context, args: $arguments| {
                        let browser = browser.clone();
                        async move {
                            let mut request = json!(args);
                            if $action == "requests" {
                                request["type"] = json!("requests");
                            } else {
                                request["type"] = json!("page");
                                request["action"] = json!($action);
                            }
                            browser
                                .action(&context, args.device.as_deref(), request)
                                .await
                        }
                    },
                )
            }};
        }
        let mut tools = vec![
            action!(
                "browser_tabs",
                "List the tabs you may use: those Fronde opened and those the user gave.",
                Tabs,
                "tabs"
            ),
            action!(
                "browser_open",
                "Open a page in the paired browser.",
                Open,
                "open"
            ),
            action!(
                "browser_navigate",
                "Navigate a Fronde tab to a new address.",
                Navigate,
                "navigate"
            ),
            action!(
                "browser_close",
                "Close a tab that Fronde opened. Leave a tab that the user gave open.",
                Tab,
                "close"
            ),
            {
                let browser = self.clone();
                let threads = hub.threads.clone();
                typed_tool_with_context(
                    "browser_request_tab",
                    "Ask the user to give you the browser tab they are looking at, with a short reason. Use it only for a page that browser_open cannot show you. Waits up to 10 minutes for the answer.",
                    true,
                    move |context, args: RequestTab| {
                        let browser = browser.clone();
                        let threads = threads.clone();
                        async move {
                            browser
                                .request_tab(&context, threads.as_deref(), args)
                                .await
                        }
                    },
                )
            },
            action!(
                "browser_snapshot",
                "Read the visible text or accessibility snapshot of a Fronde tab.",
                Snapshot,
                "snapshot"
            ),
            action!(
                "browser_click",
                "Click an element in a Fronde tab by reference or selector.",
                Click,
                "click"
            ),
            {
                let browser = self.clone();
                let secrets = secrets.clone();
                let threads = hub.threads.clone();
                typed_tool_with_context(
                    "browser_type",
                    "Replace the text in a field in a Fronde tab. Give text, or secret_ref from user_secret for a password field only.",
                    true,
                    move |context, args: Type| {
                        let browser = browser.clone();
                        let secrets = secrets.clone();
                        let threads = threads.clone();
                        async move {
                            browser
                                .type_action(&context, secrets.as_deref(), threads.as_deref(), args)
                                .await
                        }
                    },
                )
            },
            action!(
                "browser_wait",
                "Wait for a selector, text or page load in a Fronde tab.",
                Wait,
                "wait"
            ),
            action!(
                "browser_screenshot",
                "Capture a Fronde tab as a PNG file. Run fronde run browser_screenshot to save it and print its path.",
                Tab,
                "screenshot"
            ),
            action!(
                "browser_download",
                "Download a file from a Fronde tab. Run fronde run browser_download to save it and print its path.",
                Download,
                "download"
            ),
            action!(
                "browser_requests",
                "Read the network record of Fronde tabs.",
                Record,
                "requests"
            ),
        ];
        if let Some(secrets) = secrets {
            let browser = self.clone();
            let export_secrets = secrets.clone();
            let export_cards = cards.clone();
            tools.push(typed_tool_with_context(
                "services_export_cookies",
                "Ask to import browser cookies for offline service requests. The owner chooses how long Fronde keeps them.",
                true,
                move |context, args| {
                    let browser = browser.clone();
                    let secrets = export_secrets.clone();
                    let cards = export_cards.clone();
                    async move { browser.export(&context, &cards, &secrets, args).await }
                },
            ));
            let browser = self.clone();
            tools.push(typed_tool_with_context(
                "services_connect",
                "Ask the user to sign in to a service in the paired browser.",
                true,
                move |context, args| {
                    let browser = browser.clone();
                    let cards = cards.clone();
                    let secrets = secrets.clone();
                    async move { browser.connect(&context, &cards, &secrets, args).await }
                },
            ));
        }
        hub.sources.start_native(Native::new("browser", tools));
    }

    async fn action(
        &self,
        context: &CallContext,
        device: Option<&str>,
        request: Value,
    ) -> ToolOutput {
        let connection = match self.connection(device).await {
            Ok(connection) => connection,
            Err(error) => return self.unavailable(&context.topic, error).await,
        };
        self.dispatch(&connection, context, request, Arc::default())
            .await
            .0
    }

    /// Asks the owner, in the extension, for the tab they look at.
    async fn request_tab(
        &self,
        context: &CallContext,
        threads: Option<&dyn ThreadControl>,
        args: RequestTab,
    ) -> ToolOutput {
        let mut notes = Notes::default();
        let reason = line(&args.reason, 200, &mut notes);
        if reason.is_empty() {
            return ToolOutput::error(
                "Give a short reason: the user reads it before they give a tab.",
            );
        }
        let from = match (&context.caller, threads) {
            (Caller::Thread(thread), Some(threads)) => threads
                .title(*thread)
                .await
                .unwrap_or_else(|| format!("thread {}", thread.0)),
            (Caller::Mcp(name), _) => name.clone(),
            (caller, _) => caller.id(),
        };
        let from = line(&from, 80, &mut notes);
        let connection = match self.connection(args.device.as_deref()).await {
            Ok(connection) => connection,
            Err(error) => return self.unavailable(&context.topic, error).await,
        };
        let request = json!({"type": "request_tab", "from": from, "reason": reason});
        // Dropping the call withdraws the request from the extension.
        let result = tokio::select! {
            result = connection.call(request, APPROVAL_TIME) => result,
            () = context.cancelled.cancelled() => Err(Failure::Timeout),
        };
        match result {
            Ok(value) => ToolOutput::ok(value),
            Err(Failure::Rejected { code, .. }) if code == "declined" => ToolOutput::error(
                "The user refused to give their tab. Do not ask again unless they want it. Continue without it, or open the page with browser_open.",
            ),
            Err(Failure::Timeout) => ToolOutput::error(
                "The user did not answer. Say in your reply which page you need and why, or open it with browser_open.",
            ),
            Err(error) => ToolOutput::error(error.hint()),
        }
    }

    async fn type_action(
        &self,
        context: &CallContext,
        secrets: Option<&SecretStore>,
        threads: Option<&dyn ThreadControl>,
        args: Type,
    ) -> ToolOutput {
        let secret_ref = match (args.text, args.secret_ref) {
            (Some(text), None) => {
                let mut request = json!({
                    "type": "page",
                    "action": "type",
                    "tab": args.tab,
                    "text": text,
                });
                if let Some(reference) = args.r#ref {
                    request["ref"] = json!(reference);
                }
                if let Some(selector) = args.selector {
                    request["selector"] = json!(selector);
                }
                if let Some(submit) = args.submit {
                    request["submit"] = json!(submit);
                }
                return self.action(context, args.device.as_deref(), request).await;
            }
            (None, Some(secret_ref)) => secret_ref,
            (Some(_), Some(_)) => {
                return ToolOutput::error("Give either text or secret_ref, not both.");
            }
            (None, None) => {
                return ToolOutput::error("Give either text or secret_ref.");
            }
        };
        // A thread's agent must prove that it calls from a turn that may use a secret.
        let allowed = match (&context.caller, threads) {
            (Caller::Thread(thread), Some(threads)) => {
                threads.is_owner_turn(*thread, context.turn).await
            }
            (Caller::Thread(_), None) => false,
            _ => true,
        };
        if !allowed {
            return ToolOutput::error(
                "a secret_ref works only in a running turn that no sub-agent's result and no background review started; end your turn saying what you need, and use it in the turn the user's next message starts",
            );
        }
        let connection = match self.connection(args.device.as_deref()).await {
            Ok(connection) => connection,
            Err(error) => return self.unavailable(&context.topic, error).await,
        };
        if args.r#ref.as_deref().is_none_or(str::is_empty)
            && args.selector.as_deref().is_none_or(str::is_empty)
        {
            return ToolOutput::error("Send \"ref\" or \"selector\".");
        }
        let Some(secrets) = secrets else {
            return ToolOutput::error(RefError.to_string());
        };
        let reserved = match secrets.reserve(&secret_ref, &context.secret_scope()) {
            Ok(reserved) => reserved,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        let Some(origin) = reserved.origin() else {
            return ToolOutput::error(
                "this secret_ref names no origin, so it cannot be typed in a page: ask the user again with user_secret and origin set to the origin of the tab, such as \"https://bank.example\"",
            );
        };
        let mut request = json!({
            "type": "page",
            "action": "type",
            "tab": args.tab,
            "text": reserved.value().expose_secret(),
            "secret": true,
            "origin": origin,
        });
        if let Some(reference) = args.r#ref {
            request["ref"] = json!(reference);
        }
        if let Some(selector) = args.selector {
            request["selector"] = json!(selector);
        }
        if let Some(submit) = args.submit {
            request["submit"] = json!(submit);
        }
        // Dropping `reserved` once the command went out consumes a single-use secret, whatever
        // happens to this call: only the extension can prove that nothing was typed.
        let sent = reserved.sent();
        let (output, typed_nothing) = self.dispatch(&connection, context, request, sent).await;
        if typed_nothing {
            reserved.release();
        }
        output
    }

    /// Sends `request` to the extension. With the output goes whether the extension proved that
    /// it typed nothing.
    async fn dispatch(
        &self,
        connection: &Connection,
        context: &CallContext,
        request: Value,
        dispatched: Arc<AtomicBool>,
    ) -> (ToolOutput, bool) {
        let requested = Duration::from_millis(request["timeout_ms"].as_u64().unwrap_or(30_000));
        let wait = match request["action"].as_str() {
            Some("screenshot") => APPROVAL_TIME,
            Some("wait") => requested + Duration::from_secs(5),
            Some("download") => requested + ACTION_TIME,
            _ => ACTION_TIME,
        };
        let file = matches!(request["action"].as_str(), Some("screenshot" | "download"));
        let writes = request["action"] == "click"
            || (request["action"] == "type" && request["submit"] == true);
        let result = tokio::select! {
            result = async {
                if matches!(request["action"].as_str(), Some("open" | "navigate")) {
                    let Some((_, origin)) = parse_start(request["url"].as_str().unwrap_or_default()) else {
                        return Err(Failure::rejected("invalid_request"));
                    };
                    connection.permission("browser", &origin.to_string()).await?;
                }
                let result = connection
                    .call_tracked(request.clone(), wait, Arc::clone(&dispatched))
                    .await;
                match result {
                    Err(Failure::OriginNotPermitted(Some(origin)))
                        if matches!(request["action"].as_str(), Some("snapshot" | "wait" | "screenshot")) =>
                    {
                        connection.permission("browser", &origin.to_string()).await?;
                        connection.call(request, wait).await
                    }
                    result => result,
                }
            } => result,
            () = context.cancelled.cancelled() => Err(Failure::Timeout),
        };
        match result {
            Ok(mut value) if file => {
                let Some(Value::String(body)) = value
                    .as_object_mut()
                    .and_then(|fields| fields.remove("body"))
                else {
                    return (ToolOutput::error(Failure::Invalid.hint()), false);
                };
                let mut output = ToolOutput::ok(value);
                output.binary_body = Some(body.into_boxed_str());
                (output, false)
            }
            Ok(value) => (ToolOutput::ok(value), false),
            Err(error)
                if writes
                    && dispatched.load(Ordering::Relaxed)
                    && (matches!(error, Failure::Disconnected | Failure::Timeout)
                        || matches!(&error, Failure::Rejected { code, .. } if code == "timeout")) =>
            {
                let hint = Failure::WriteOutcomeUnknown(Box::new(error)).hint();
                (ToolOutput::error(hint), false)
            }
            Err(error) => {
                let typed_nothing = types_nothing(&error);
                (ToolOutput::error(error.hint()), typed_nothing)
            }
        }
    }

    async fn connect(
        &self,
        context: &CallContext,
        cards: &Cards,
        secrets: &SecretStore,
        args: Connect,
    ) -> ToolOutput {
        if !is_valid_name(&args.service) {
            return ToolOutput::error(
                "Use a service name with lowercase letters, digits or underscores.",
            );
        }
        let Some((url, origin)) = parse_start(&args.start) else {
            return ToolOutput::error("Give an HTTP or HTTPS sign-in address without credentials.");
        };
        let allowed = AllowedOrigin {
            service: args.service.clone(),
            authority: origin.authority(),
            origin: origin.to_string(),
            operations: None,
        };
        let Ok(existing) = services::list(&self.database).await else {
            return ToolOutput::error(DATABASE_HINT);
        };
        let current = existing
            .into_iter()
            .find(|(service, _)| service.name == args.service);
        let switches_to_browser = current
            .as_ref()
            .is_some_and(|(service, _)| service.via == "direct");
        let origins = current.map_or_else(Vec::new, |(_, origins)| origins);
        if origins
            .iter()
            .any(|origin| origin.authority == allowed.authority && origin.origin != allowed.origin)
        {
            return ToolOutput::error(services::OriginConflict.to_string());
        }
        let origins: Vec<_> = origins.into_iter().map(|origin| origin.origin).collect();
        let connection = match self.connection(args.device.as_deref()).await {
            Ok(connection) => connection,
            Err(error) => return self.unavailable(&context.topic, error).await,
        };
        let transport = if switches_to_browser {
            "\n\nCe service utilise actuellement une connexion directe. Si tu confirmes, il utilisera le navigateur."
        } else {
            ""
        };
        let card = confirmation(
            format!(
                "Connecter {}\n\nOuvre la demande dans l’extension Fronde pour te connecter à {origin}. Confirme ici ou dans l’extension quand tu as terminé.{transport}",
                args.service
            ),
            "Confirmer la connexion",
        );
        let waiter = match cards.open(context, card).await {
            Ok(waiter) => waiter,
            Err(error) => return error,
        };
        let id = waiter.id();
        let request = json!({"type": "sign_in", "service": args.service, "url": url.as_str(), "origins": origins});
        let confirmation = async {
            match waiter.wait().await {
                Resolution::Answered(Response::Form { .. }) => Ok(()),
                Resolution::Declined => Err(Failure::rejected("declined")),
                _ => Err(Failure::CardClosed),
            }
        };
        let signed_in = tokio::select! {
            biased;
            () = context.cancelled.cancelled() => Err("The call ended. Ask again during an active turn.".to_owned()),
            result = connection.call_with_confirmation(request, APPROVAL_TIME, Arc::default(), confirmation) => {
                result
                    .map_err(|error| match &error {
                        Failure::Rejected { code, .. } if code == "declined" => {
                            "The user declined the sign-in. Continue without connecting the service.".into()
                        }
                        _ => error.hint(),
                    })
                    .and_then(|value| {
                        serde_json::from_value::<SignInResult>(value)
                            .map(|result| result.tab)
                            .map_err(|_| Failure::Invalid.hint())
                    })
            },
        };
        cards.close(id).await;
        let tab = match signed_in {
            Ok(tab) => tab,
            Err(error) => return ToolOutput::error(error),
        };
        let policy = args.bank.then_some("read_only");
        match services::save(secrets, allowed, policy, Some("browser"), None).await {
            Ok(()) => ToolOutput::ok(json!({
                "service": args.service, "via": "browser", "origin": origin.to_string(), "tab": tab
            })),
            Err(error) if error.is::<services::OriginConflict>() => {
                ToolOutput::error(services::OriginConflict.to_string())
            }
            Err(_) => ToolOutput::error(DATABASE_HINT),
        }
    }

    async fn export(
        &self,
        context: &CallContext,
        cards: &Cards,
        secrets: &SecretStore,
        args: Export,
    ) -> ToolOutput {
        let expires = match args.expires.as_deref().map(parse_expiry).transpose() {
            Ok(expires) => expires,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        let origins = match services::list(&self.database).await {
            Ok(services) => services
                .into_iter()
                .find(|(service, _)| service.name == args.service && service.via == "browser")
                .map(|(_, origins)| origins),
            Err(_) => return ToolOutput::error(DATABASE_HINT),
        };
        let Some(origins) = origins.filter(|origins| !origins.is_empty()) else {
            return ToolOutput::error("Choose a browser service from fronde services ls.");
        };
        // Only an origin that may receive credentials gets cookies, and has an expiry to report.
        let carries = |origin: &&AllowedOrigin| {
            Origin::parse(&origin.origin).is_ok_and(|origin| origin.carries_credentials())
        };
        let first = origins.iter().find(carries).cloned();
        let requested: Vec<_> = origins
            .iter()
            .filter(carries)
            .map(|origin| &origin.origin)
            .collect();
        // A browser's session is not to be kept for ever unless the owner says so.
        let mut lifetime = Some(expires.unwrap_or(A_MONTH));
        let value = if requested.is_empty() {
            json!({"cookies": []})
        } else {
            if let Err(error) = self.connection(args.device.as_deref()).await {
                return self.unavailable(&context.topic, error).await;
            }
            let choice = LifetimeChoice::new(lifetime);
            lifetime = match ask_lifetime(context, cards, &args.service, &choice).await {
                Ok(lifetime) => lifetime,
                Err(error) => return error,
            };
            // The browser may have reconnected while the card waited.
            let connection = match self.connection(args.device.as_deref()).await {
                Ok(connection) => connection,
                Err(error) => return self.unavailable(&context.topic, error).await,
            };
            let request = json!({
                "type": "export_cookies", "service": args.service,
                "origins": requested,
            });
            let result = tokio::select! {
                result = connection.call(request, APPROVAL_TIME) => result,
                () = context.cancelled.cancelled() => return ToolOutput::error("The call ended. Ask again if the user needs offline access."),
            };
            match result {
                Ok(value) => value,
                Err(error) => return ToolOutput::error(error.hint()),
            }
        };
        match cookies::save(secrets, &args.service, origins, value, lifetime).await {
            Ok(summary) => {
                let mut result = json!({
                    "service": args.service,
                    "cookies": summary.cookies,
                    "dropped": summary.dropped,
                    "skipped_origins": summary.skipped_origins,
                });
                if let Some(first) = first
                    && let Ok(Placed::Kept(retention)) =
                        browser_cookies::retention(&self.database, Some(secrets), &first).await
                {
                    result["expires_at"] = json!(retention.expires_at);
                }
                ToolOutput::ok(result)
            }
            Err(_) => ToolOutput::error(
                "Check the service origins and the node secret store, then export again.",
            ),
        }
    }
}

impl Connection {
    pub(crate) async fn permission(&self, service: &str, origin: &str) -> Result<(), Failure> {
        let result = self
            .call(
                json!({"type":"permission", "service":service, "origin":origin}),
                APPROVAL_TIME,
            )
            .await?;
        if result["granted"] != true {
            return Err(Failure::Invalid);
        }
        Ok(())
    }
}

fn parse_start(start: &str) -> Option<(Url, Origin)> {
    let url = Url::parse(start).ok()?;
    let origin = Origin::of_url(&url).ok()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || origin.ip().is_some_and(is_never_allowed)
    {
        return None;
    }
    Some((url, origin))
}
