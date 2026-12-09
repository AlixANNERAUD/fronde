use super::{Browser, Connection, Failure, cookies};
use fronde_db::services::{self, AllowedOrigin};
use fronde_hub::Hub;
use fronde_hub::config::is_valid_name;
use fronde_hub::origin::{Origin, is_never_allowed};
use fronde_hub::source::Native;
use fronde_hub::threads::ThreadControl;
use fronde_hub::tools::{CallContext, ToolOutput, typed_tool_with_context};
use fronde_protocol::{Card, Response, ThreadId};
use fronde_requests::{Ask, Caller, Requests, Resolution, Waiter};
use reqwest::Url;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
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
arguments!(Type { tab: u64, r#ref: Option<String>, selector: Option<String>, text: String, submit: Option<bool> });
arguments!(Wait { tab: u64, selector: Option<String>, text: Option<String>, timeout_ms: Option<u32> });
arguments!(Download { tab: u64, url: Option<String>, r#ref: Option<String>, selector: Option<String>, timeout_ms: Option<u32> });
arguments!(Record { tab: Option<u64>, after: Option<u64>, limit: Option<u32> });

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Text,
    Accessibility,
}

impl Browser {
    pub(crate) fn register(self: &Arc<Self>, hub: &Hub) {
        let cards = Cards::new(hub);
        let backends = hub.config.master_key_backends().ok();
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
                "List the tabs opened by Fronde.",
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
            action!("browser_close", "Close a Fronde tab.", Tab, "close"),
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
            action!(
                "browser_type",
                "Replace the text in a field in a Fronde tab.",
                Type,
                "type"
            ),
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
        if let Some(backends) = backends {
            let browser = self.clone();
            let export_cards = cards.clone();
            let export_backends = backends.clone();
            tools.push(typed_tool_with_context(
                "services_export_cookies",
                "Ask to import browser cookies for offline service requests.",
                true,
                move |context, args| {
                    let browser = browser.clone();
                    let cards = export_cards.clone();
                    let backends = export_backends.clone();
                    async move { browser.export(&context, &cards, &backends, args).await }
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
                    let backends = backends.clone();
                    async move { browser.connect(&context, &cards, &backends, args).await }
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
            Err(error) => return ToolOutput::error(error.hint()),
        };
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
        let dispatched = Arc::default();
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
                    return ToolOutput::error(Failure::Invalid.hint());
                };
                let mut output = ToolOutput::ok(value);
                output.binary_body = Some(body.into_boxed_str());
                output
            }
            Ok(value) => ToolOutput::ok(value),
            Err(error)
                if writes
                    && dispatched.load(Ordering::Relaxed)
                    && (matches!(error, Failure::Disconnected | Failure::Timeout)
                        || matches!(&error, Failure::Rejected { code, .. } if code == "timeout")) =>
            {
                ToolOutput::error(Failure::WriteOutcomeUnknown(Box::new(error)).hint())
            }
            Err(error) => ToolOutput::error(error.hint()),
        }
    }

    async fn connect(
        &self,
        context: &CallContext,
        cards: &Cards,
        backends: &fronde_db::master_key::Backends,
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
            Err(error) => {
                if matches!(error, Failure::Disconnected) {
                    cards
                        .disconnected(thread_of(context), &args.service, false)
                        .await;
                }
                return ToolOutput::error(error.hint());
            }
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
        match services::save(
            &self.database,
            backends,
            allowed,
            policy,
            Some("browser"),
            None,
        )
        .await
        {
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
        backends: &fronde_db::master_key::Backends,
        args: Export,
    ) -> ToolOutput {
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
        let requested: Vec<_> = origins
            .iter()
            .filter(|origin| {
                Origin::parse(&origin.origin).is_ok_and(|origin| origin.carries_credentials())
            })
            .map(|origin| &origin.origin)
            .collect();
        let value = if requested.is_empty() {
            json!({"cookies": []})
        } else {
            let connection = match self.connection(args.device.as_deref()).await {
                Ok(connection) => connection,
                Err(error) => {
                    if matches!(error, Failure::Disconnected) {
                        cards
                            .disconnected(thread_of(context), &args.service, false)
                            .await;
                    }
                    return ToolOutput::error(error.hint());
                }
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
        match cookies::save(&self.database, backends, &args.service, origins, value).await {
            Ok(summary) => ToolOutput::ok(json!({
                "service": args.service,
                "cookies": summary.cookies,
                "dropped": summary.dropped,
                "skipped_origins": summary.skipped_origins,
            })),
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

fn thread_of(context: &CallContext) -> Option<ThreadId> {
    if let Caller::Thread(thread) = context.caller {
        Some(thread)
    } else {
        None
    }
}
