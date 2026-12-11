use super::{A_MONTH, LifetimeChoice, credentials, list, operations};
use crate::config::is_valid_name;
use crate::origin::{Locality, Origin, is_never_allowed};
use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool, typed_tool_with_context};
use crate::user::{Asking, DEFAULT_TIMEOUT_MS, NotShown};
use chrono::{DateTime, Utc};
use fronde_db::DatabaseConnection;
use fronde_db::secret_store::{Placed, SecretStore, parse_expiry};
use fronde_db::services::{self, AllowedOrigin, journal};
use fronde_protocol::request::{PermissionChoice, PermissionKind};
use fronde_protocol::{Card, Field, FieldValue, Response};
use fronde_requests::{Ask, Caller, Resolution};
use schemars::JsonSchema;
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Add {
    name: String,
    origin: String,
    /// Keep the current policy when omitted. A new service defaults to lease.
    policy: Option<Policy>,
    /// Use the read-only policy for a bank unless an explicit policy is supplied.
    #[serde(default)]
    bank: bool,
    /// Ask for an API token or a browser command. Use none for a service without credentials.
    #[serde(default)]
    credential: Credential,
    /// Header for a token. The default is Authorization with the Bearer scheme.
    header: Option<String>,
    /// Lifetime that the card offers first, such as 12h or 30d. The owner makes the choice.
    expires: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Remove {
    name: String,
}

#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Policy {
    ReadOnly,
    Lease,
    Allow,
}

impl Policy {
    fn name(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Lease => "lease",
            Self::Allow => "allow",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "lecture seule",
            Self::Lease => "autorisation par lot",
            Self::Allow => "écritures sans autorisation",
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Credential {
    #[default]
    Token,
    Curl,
    None,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Lease {
    service: String,
    /// Plan shown in full on the approval card.
    plan: String,
    /// Maximum number of writes during the next 30 minutes.
    max: u32,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Journal {
    service: String,
    /// Include entries at or after this RFC 3339 timestamp.
    since: Option<String>,
    /// Resume after this entry number.
    after: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Schema {
    service: String,
    /// Host and optional port as listed by services_list.
    authority: String,
    /// OpenAPI 3 document or GraphQL introspection result in JSON.
    document: Value,
    /// OpenAPI base path or GraphQL endpoint path.
    path: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Describe {
    name: String,
}

pub(crate) fn service_tools(
    db: &DatabaseConnection,
    asking: Option<Asking>,
    secrets: Option<Arc<SecretStore>>,
) -> Vec<Tool> {
    let mut tools = vec![
        typed_tool(
            "services_list",
            "List services, their gateway route and when their credentials expire.",
            false,
            {
                let db = db.clone();
                let secrets = secrets.clone();
                move |_: List| {
                    let db = db.clone();
                    let secrets = secrets.clone();
                    async move {
                        match list(&db, secrets.as_deref()).await {
                            Ok(services) => ToolOutput::ok(services),
                            Err(error) => failed(error),
                        }
                    }
                }
            },
        ),
        typed_tool(
            "services_journal",
            "Read a page of service writes.",
            false,
            {
                let db = db.clone();
                move |args| {
                    let db = db.clone();
                    async move { read_journal(&db, args).await }
                }
            },
        ),
        typed_tool(
            "services_schema",
            "Index published API operations for a service origin.",
            true,
            {
                let db = db.clone();
                move |args| {
                    let db = db.clone();
                    async move { save_schema(&db, args).await }
                }
            },
        ),
        typed_tool(
            "services_describe",
            "Describe a published API operation found by search.",
            false,
            {
                let db = db.clone();
                move |args: Describe| {
                    let db = db.clone();
                    async move {
                        match operations::describe(&db, &args.name).await {
                            Ok(Some(operation)) => ToolOutput::ok(operation),
                            Ok(None) => {
                                ToolOutput::error("Use an operation name from fronde search.")
                            }
                            Err(error) => failed(error),
                        }
                    }
                }
            },
        ),
    ];
    if let Some(asking) = asking {
        tools.push(typed_tool_with_context(
            "services_lease",
            "Ask for approval for a batch of service writes.",
            false,
            {
                let db = db.clone();
                let asking = asking.clone();
                move |context, args| {
                    let db = db.clone();
                    let asking = asking.clone();
                    async move { lease(&db, &asking, context, args).await }
                }
            },
        ));
        tools.push(typed_tool_with_context(
            "services_remove",
            "Ask to remove a service and its credentials.",
            false,
            {
                let db = db.clone();
                let asking = asking.clone();
                let secrets = secrets.clone();
                move |context, args| {
                    let db = db.clone();
                    let asking = asking.clone();
                    let secrets = secrets.clone();
                    async move { remove(&db, secrets.as_deref(), &asking, context, args).await }
                }
            },
        ));
        if let Some(secrets) = secrets {
            let db = db.clone();
            tools.push(typed_tool_with_context(
                "services_add",
                "Ask to configure a service and its origin credentials. The owner chooses how long the credentials last.",
                false,
                move |context, args| {
                    let db = db.clone();
                    let asking = asking.clone();
                    let secrets = secrets.clone();
                    async move { add(&db, &secrets, &asking, context, args).await }
                },
            ));
        }
    }
    tools
}

fn failed(error: anyhow::Error) -> ToolOutput {
    tracing::error!("The service operation failed: {error:#}");
    ToolOutput::error("The service operation failed. Retry or ask the owner to check the node.")
}

async fn save_schema(db: &DatabaseConnection, args: Schema) -> ToolOutput {
    let catalogue = match operations::catalogue(&args.document, args.path.as_deref()) {
        Ok(catalogue) => catalogue,
        Err(error) => return ToolOutput::error(error.to_string()),
    };
    match services::save_operations(
        db,
        &args.service,
        &args.authority.to_ascii_lowercase(),
        catalogue,
    )
    .await
    {
        Ok(true) => ToolOutput::ok(json!({"service": args.service, "authority": args.authority})),
        Ok(false) => ToolOutput::error("Choose a service and host from fronde services ls."),
        Err(error) => failed(error),
    }
}

async fn read_journal(db: &DatabaseConnection, args: Journal) -> ToolOutput {
    if !is_valid_name(&args.service) || args.after.is_some_and(|after| after < 0) {
        return ToolOutput::error(
            "Use a service name from services_list and a valid entry number.",
        );
    }
    let since = match args
        .since
        .as_deref()
        .map(DateTime::parse_from_rfc3339)
        .transpose()
    {
        Ok(since) => since.map(|time| time.with_timezone(&Utc)),
        Err(_) => {
            return ToolOutput::error("Use an RFC 3339 timestamp for since, with a time zone.");
        }
    };
    match journal::page(db, &args.service, since, args.after.unwrap_or_default()).await {
        Ok(entries) => {
            let next = if entries.len() as u64 == journal::PAGE_SIZE {
                entries.last().map(|entry| entry.id)
            } else {
                None
            };
            ToolOutput::ok(json!({"entries": entries, "after": next}))
        }
        Err(error) => failed(error),
    }
}

async fn answer(
    asking: &Asking,
    context: &CallContext,
    card: Card,
    admin_only: bool,
    secret_fields: bool,
) -> Result<Response, ToolOutput> {
    if asking.threads.is_some()
        && matches!(context.caller, Caller::Thread(_))
        && context.turn.is_none()
    {
        return Err(ToolOutput::error(
            "Ask again during an active turn to show the card.",
        ));
    }
    let ask = Ask {
        topic: context.topic.clone(),
        turn: context.turn,
        caller: context.caller.clone(),
        client_request_id: None,
        card,
        admin_only,
        timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS),
        tied: true,
        secret_fields,
        proposal: None,
    };
    let waiter = asking
        .open("services", context, ask)
        .await
        .map_err(|reason| {
            let message = match reason {
                NotShown::Refused(message) => message,
                NotShown::TurnOver => {
                    "Your turn ended. Ask again during an active turn.".to_owned()
                }
                _ => {
                    "The card could not open. Retry or ask the owner to check the node.".to_owned()
                }
            };
            ToolOutput::error(message)
        })?;
    let request = waiter.id();
    let resolution = tokio::select! {
        biased;
        resolution = waiter.wait() => resolution,
        () = context.cancelled.cancelled() => {
            if let Err(error) = asking.requests.cancel(request).await {
                tracing::error!("Cannot cancel service request {request}: {error:#}");
            }
            Resolution::Cancelled
        }
    };
    match resolution {
        Resolution::Answered(response) => Ok(response),
        Resolution::Declined => Err(ToolOutput::error(
            "The user declined. Continue without this permission.",
        )),
        _ => Err(ToolOutput::error(
            "The card closed. Ask again if the user still needs this action.",
        )),
    }
}

async fn lease(
    db: &DatabaseConnection,
    asking: &Asking,
    context: CallContext,
    args: Lease,
) -> ToolOutput {
    let Caller::Thread(thread) = context.caller else {
        return ToolOutput::error(
            "A lease belongs to a thread. Run fronde lease from that thread.",
        );
    };
    if !is_valid_name(&args.service) || args.max == 0 || args.plan.trim().is_empty() {
        return ToolOutput::error("Give a service name, a write plan and a positive maximum.");
    }
    match services::find(db, &args.service).await {
        Ok(Some(service)) if service.policy == "lease" => {}
        Ok(_) => {
            return ToolOutput::error("Choose a service with the lease policy from services_list.");
        }
        Err(error) => return failed(error),
    }
    let card = permission(
        format!(
            "Autoriser jusqu'à {} écritures sur {} pendant 30 minutes",
            args.max, args.service
        ),
        args.plan,
    );
    if card.check().is_err() {
        return ToolOutput::error(
            "Shorten the plan to 4000 characters and 300 characters per line. Use visible text.",
        );
    }
    match answer(asking, &context, card, false, false).await {
        Ok(Response::Permission { choice }) if choice == "allow" => {}
        Ok(_) => {
            return ToolOutput::error(
                "The user declined. Continue without writing to the service.",
            );
        }
        Err(error) => return error,
    }
    match journal::open_lease(db, &args.service, thread.0, args.max, Utc::now()).await {
        Ok(expires_at) => ToolOutput::ok(
            json!({"service": args.service, "max": args.max, "expires_at": expires_at}),
        ),
        Err(error) => failed(error),
    }
}

fn permission(title: String, body: String) -> Card {
    Card::Permission {
        title,
        body: Some(body),
        tool: None,
        options: vec![
            PermissionChoice {
                id: "allow".into(),
                kind: PermissionKind::AllowOnce,
                label: None,
                detail: None,
            },
            PermissionChoice {
                id: "deny".into(),
                kind: PermissionKind::RejectOnce,
                label: None,
                detail: None,
            },
        ],
        truncated: false,
        replaced: false,
    }
}

async fn remove(
    db: &DatabaseConnection,
    secrets: Option<&SecretStore>,
    asking: &Asking,
    context: CallContext,
    args: Remove,
) -> ToolOutput {
    const MISSING: &str = "Choose a service from fronde services ls.";
    if !matches!(context.caller, Caller::Thread(_) | Caller::Mcp(_)) {
        return ToolOutput::error("Ask from a conversation or an authenticated client.");
    }
    if !is_valid_name(&args.name) {
        return ToolOutput::error(MISSING);
    }
    match services::find(db, &args.name).await {
        Ok(Some(_)) => {}
        Ok(None) => return ToolOutput::error(MISSING),
        Err(error) => return failed(error),
    }
    let card = Card::Form {
        message: format!(
            "Supprimer le service {} ? Les origines, les identifiants et les autorisations seront supprimés. Le journal sera conservé.",
            args.name
        ),
        fields: Vec::new(),
        submit: Some("Supprimer".to_owned()),
        url: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        body: None,
    };
    match answer(asking, &context, card, true, false).await {
        Ok(Response::Form { .. }) => {}
        Ok(_) => return ToolOutput::error("The user declined. Keep the service."),
        Err(error) => return error,
    }
    match services::remove(db, secrets, &args.name).await {
        Ok(true) => ToolOutput::ok(json!({"removed": args.name})),
        Ok(false) => ToolOutput::error(MISSING),
        Err(error) => failed(error),
    }
}

async fn add(
    db: &DatabaseConnection,
    secrets: &SecretStore,
    asking: &Asking,
    context: CallContext,
    args: Add,
) -> ToolOutput {
    if !matches!(context.caller, Caller::Thread(_) | Caller::Mcp(_)) {
        return ToolOutput::error("Ask from a conversation or an authenticated client.");
    }
    if !is_valid_name(&args.name) {
        return ToolOutput::error(
            "Use a service name with 1 to 64 lowercase letters, digits or underscores. Start with a letter.",
        );
    }
    let Ok(origin) = Origin::parse(&args.origin) else {
        return ToolOutput::error("Give an HTTP or HTTPS origin with a host and optional port.");
    };
    if origin.ip().is_some_and(is_never_allowed) {
        return ToolOutput::error(
            "Choose an origin outside link-local and cloud metadata addresses.",
        );
    }
    if !origin.is_https() && origin.locality() == Locality::Public {
        return ToolOutput::error("Use HTTPS for a public origin.");
    }
    if !matches!(args.credential, Credential::None) && !origin.carries_credentials() {
        return ToolOutput::error("Use HTTPS to send credentials off this machine.");
    }
    let header = args.header.as_deref().unwrap_or("Authorization");
    if args.header.is_some() && !matches!(args.credential, Credential::Token) {
        return ToolOutput::error("Set header only when asking for an API token.");
    }
    if let Err(error) = credentials::check_token_header(header) {
        return ToolOutput::error(error.to_string());
    }
    if args.expires.is_some() && matches!(args.credential, Credential::None) {
        return ToolOutput::error("Set expires only when asking for a credential.");
    }
    // The approval saves all three: the card must show them whole.
    if asking
        .requests
        .holds_secret(
            &context.caller,
            &[
                &args.name,
                &args.origin,
                &origin.to_string(),
                &origin.authority(),
                header,
            ],
        )
        .await
    {
        return ToolOutput::error(
            "The name, the origin or the header holds a secret that the user keeps. Give them without it.",
        );
    }
    let expires = match args.expires.as_deref().map(parse_expiry).transpose() {
        Ok(expires) => expires,
        Err(error) => return ToolOutput::error(error.to_string()),
    };
    // An API token ends when the service says; a copied request is a browser session, which
    // is not to be kept for ever unless the owner says so.
    let lifetime = LifetimeChoice::new(expires.or(match args.credential {
        Credential::Curl => Some(A_MONTH),
        Credential::Token | Credential::None => None,
    }));
    let policy = args.policy.or(args.bank.then_some(Policy::ReadOnly));
    let label = policy.map_or("réglage actuel, ou autorisation par lot", Policy::label);
    let message = format!("Service {} pour {origin}.\nÉcritures : {label}.", args.name);
    let field = match args.credential {
        Credential::Token => Some((
            "Jeton d'accès",
            format!("Le jeton sera envoyé dans l'en-tête {header} à cette origine."),
        )),
        Credential::Curl => Some((
            "Copy as cURL",
            "Colle la commande cURL (bash) copiée depuis le panneau Réseau du navigateur."
                .to_owned(),
        )),
        Credential::None => None,
    };
    let secret_fields = field.is_some();
    let mut fields: Vec<_> = field
        .into_iter()
        .map(|(title, description)| Field::Secret {
            key: "credential".to_owned(),
            title: title.to_owned(),
            description: Some(description),
            required: true,
        })
        .collect();
    if secret_fields {
        fields.push(lifetime.field());
    }
    let card = Card::Form {
        message,
        fields,
        submit: Some("Enregistrer".to_owned()),
        url: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        body: None,
    };
    if card.check().is_err() {
        return ToolOutput::error("Use a shorter origin or header name.");
    }
    let credential = match answer(asking, &context, card, true, secret_fields).await {
        Ok(Response::Form { .. }) if !secret_fields => None,
        Ok(Response::Form { mut values }) if secret_fields => {
            let picked = lifetime.picked(&values);
            let (Some(FieldValue::Secret(value)), Some(picked)) =
                (values.remove("credential"), picked)
            else {
                return ToolOutput::error("Open a new setup card and enter the credential.");
            };
            let value = SecretString::from(value.secret.into_inner());
            let encoded = match args.credential {
                Credential::Token => credentials::token(args.header.as_deref(), &value),
                Credential::Curl => credentials::curl(&value, &origin),
                Credential::None => unreachable!(),
            };
            match encoded {
                Ok(encoded) => Some((encoded, picked)),
                Err(error) => return ToolOutput::error(error.to_string()),
            }
        }
        Ok(_) => {
            return ToolOutput::error(
                "The user declined. Continue without configuring the service.",
            );
        }
        Err(error) => return error,
    };
    let allowed = AllowedOrigin {
        service: args.name.clone(),
        authority: origin.authority(),
        origin: origin.to_string(),
        operations: None,
    };
    if let Err(error) = services::save(
        secrets,
        allowed.clone(),
        policy.map(Policy::name),
        None,
        credential
            .as_ref()
            .map(|(value, lifetime)| (value, *lifetime)),
    )
    .await
    {
        return failed(error);
    }
    let mut result = json!({"name": args.name, "origin": origin.to_string()});
    if credential.is_some() {
        match services::credential_retention(db, Some(secrets), &allowed).await {
            Ok(Placed::Kept(retention)) => {
                result["expires_at"] = json!(retention.expires_at);
            }
            Ok(_) => {}
            Err(error) => return failed(error),
        }
    }
    ToolOutput::ok(result)
}
