use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use chrono_tz::Tz;
use fronde_db::DatabaseConnection;
use fronde_entity::schedules;
use fronde_protocol::request::{Card, Response};
use fronde_requests::{Ask, Caller, Resolution};
use schemars::JsonSchema;
use sea_orm::{ActiveValue::Set, EntityTrait, QueryOrder};
use serde::Deserialize;
use serde_json::json;

use super::Rule;
use crate::config::{Config, PROVIDERS, runs_background_turns};
use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool, typed_tool_with_context};
use crate::user::{Asking, NotShown, check_asker};

const PROPOSE: &str = "schedules_propose";
const REMOVE: &str = "schedules_remove";
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Proposal {
    /// A one-line title of at most 100 characters.
    title: String,
    /// Five cron fields: minute, hour, day of month, month, day of week.
    rule: String,
    /// The task to send at each run, or "Use the skill <name>". Do not include secrets.
    task: String,
    /// Use the default provider when absent.
    provider: Option<String>,
    /// Use the provider's default account when absent.
    account: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Removal {
    /// The schedule ID from schedules_list.
    id: i64,
}

struct Schedules {
    db: DatabaseConnection,
    timezone: Tz,
    accounts: Vec<(String, String)>,
    /// The default provider: the first of [`PROVIDERS`] with an account.
    node_provider: &'static str,
    asking: Asking,
}

pub(crate) fn tools(db: DatabaseConnection, config: &Config, asking: Asking) -> Vec<Tool> {
    let accounts: Vec<(String, String)> = config
        .accounts()
        .into_iter()
        .map(|account| (account.name, account.provider))
        .collect();
    let node_provider = PROVIDERS
        .into_iter()
        .find(|provider| accounts.iter().any(|(_, on)| on == provider))
        .unwrap_or(PROVIDERS[0]);
    let schedules = Arc::new(Schedules {
        db,
        timezone: config.data.timezone,
        accounts,
        node_provider,
        asking,
    });
    vec![
        typed_tool_with_context(
            PROPOSE,
            "Propose a recurring task. Wait for the owner's approval before it is saved. In a shell, give the command a 10-minute timeout.",
            false,
            {
                let schedules = schedules.clone();
                move |context, proposal| {
                    let schedules = schedules.clone();
                    async move { schedules.propose(context, proposal).await }
                }
            },
        ),
        typed_tool(
            "schedules_list",
            "List recurring tasks and their next run times.",
            false,
            {
                let schedules = schedules.clone();
                move |_: List| {
                    let schedules = schedules.clone();
                    async move { schedules.list().await }
                }
            },
        ),
        typed_tool_with_context(
            REMOVE,
            "Ask the owner to approve removal of a recurring task by ID. In a shell, give the command a 10-minute timeout.",
            false,
            move |context, removal: Removal| {
                let schedules = schedules.clone();
                async move { schedules.remove(context, removal.id).await }
            },
        ),
    ]
}

impl Schedules {
    async fn propose(&self, context: CallContext, proposal: Proposal) -> ToolOutput {
        let title = proposal.title.trim();
        let task = proposal.task.trim();
        if title.is_empty()
            || title.chars().count() > 100
            || fronde_protocol::text::first_hidden(title, false).is_some()
        {
            return ToolOutput::error("give a one-line title of 1 to 100 characters");
        }
        if task.is_empty()
            || task.chars().count() > 1400
            || fronde_protocol::text::first_hidden(task, true).is_some()
        {
            return ToolOutput::error(
                "give a task of 1 to 1400 characters, with no hidden characters",
            );
        }
        let provider = proposal.provider.as_deref().unwrap_or(self.node_provider);
        if !PROVIDERS.contains(&provider) {
            return ToolOutput::error("leave provider out to use the node's configured provider");
        }
        if !runs_background_turns(provider) {
            return ToolOutput::error(
                "Antigravity only runs turns started by the owner. Set provider to claude, codex or opencode.",
            );
        }
        if !self.accounts.iter().any(|(_, on)| on == provider) {
            return ToolOutput::error(format!(
                "provider {provider} has no account on this node: set provider to one that has an account, or leave it out"
            ));
        }
        let account_label = match &proposal.account {
            Some(account)
                if self
                    .accounts
                    .iter()
                    .any(|(name, on)| name == account && on == provider) =>
            {
                account.as_str()
            }
            Some(_) => {
                return ToolOutput::error(
                    "give a configured account for the provider, or omit account to use its default",
                );
            }
            None => "compte par défaut",
        };
        let rule = match Rule::parse(&proposal.rule) {
            Ok(rule) => rule,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        // The approval saves all three: the card must show them whole.
        if self
            .asking
            .requests
            .holds_secret(&context.caller, &[title, task, rule.expression()])
            .await
        {
            return ToolOutput::error(
                "the title, the task or the rule holds a secret that the user keeps; write them without it, such as a task \"Use the skill <name>\"",
            );
        }
        let times = match rule.preview(Utc::now(), self.timezone) {
            Ok(times) => times,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        let times = times
            .map(|time| time.format("%d/%m/%Y à %H h %M (%:z)").to_string())
            .join("\n");
        let message = format!(
            "Créer le planning « {title} » ?\n\n{}\n{provider} / {account_label}\n\nProchaines exécutions ({})\n{times}\n\nTâche\n{task}",
            rule.french(),
            self.timezone,
        );
        if let Err(output) = self
            .approve(&context, PROPOSE, message, "Créer le planning")
            .await
        {
            return output;
        }
        let now = Utc::now();
        let next = match rule.next(now, self.timezone) {
            Ok(next) => next,
            Err(error) => return ToolOutput::error(error.to_string()),
        };
        let row = schedules::ActiveModel {
            title: Set(title.into()),
            task: Set(task.into()),
            rule: Set(rule.expression().into()),
            provider: Set(provider.into()),
            account: Set(proposal.account),
            created_at: Set(now),
            last_run: Set(None),
            next_run: Set(next.to_utc()),
            enabled: Set(true),
            ..Default::default()
        };
        match schedules::Entity::insert(row)
            .exec_with_returning(&self.db)
            .await
        {
            Ok(row) => ToolOutput::ok(json!({"status": "created", "schedule": row})),
            Err(error) => database_error(PROPOSE, error),
        }
    }

    async fn list(&self) -> ToolOutput {
        match schedules::Entity::find()
            .order_by_asc(schedules::Column::Id)
            .all(&self.db)
            .await
        {
            Ok(rows) => {
                let listed: Vec<_> = rows
                    .into_iter()
                    .map(|row| {
                        let mut entry = json!(row);
                        if !row.enabled {
                            entry["next_run"] = json!(null);
                        }
                        entry
                    })
                    .collect();
                ToolOutput::ok(listed)
            }
            Err(error) => database_error("schedules_list", error),
        }
    }

    async fn remove(&self, context: CallContext, id: i64) -> ToolOutput {
        let row = match schedules::Entity::find_by_id(id).one(&self.db).await {
            Ok(Some(row)) => row,
            Ok(None) => {
                return ToolOutput::error("no such schedule; use schedules_list to find its ID");
            }
            Err(error) => return database_error(REMOVE, error),
        };
        // A stored rule that this version cannot read is still shown, and can still be removed.
        let rule = Rule::parse(&row.rule).map_or_else(|_| row.rule.clone(), |rule| rule.french());
        let message = format!(
            "Supprimer le planning n° {} « {} » ?\n\n{rule}\n\nLes exécutions déjà lancées continuent.",
            row.id, row.title
        );
        if let Err(output) = self
            .approve(&context, REMOVE, message, "Supprimer le planning")
            .await
        {
            return output;
        }
        match schedules::Entity::delete_by_id(id).exec(&self.db).await {
            Ok(_) => ToolOutput::ok(json!({"status": "removed", "id": id})),
            Err(error) => database_error(REMOVE, error),
        }
    }

    async fn approve(
        &self,
        context: &CallContext,
        tool: &str,
        message: String,
        submit: &str,
    ) -> Result<(), ToolOutput> {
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
            timeout: APPROVAL_TIMEOUT,
            tied: true,
            secret_fields: false,
            proposal: None,
        };
        let waiter = self
            .asking
            .open(tool, context, ask)
            .await
            .map_err(|error| {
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
                if let Err(error) = self.asking.requests.cancel(id).await {
                    tracing::error!("cannot cancel schedule approval {id}: {error:#}");
                }
                Resolution::Cancelled
            }
        };
        let status = match resolution {
            Resolution::Answered(Response::Form { .. }) => return Ok(()),
            Resolution::Declined => "declined",
            Resolution::Expired => "expired",
            _ => "cancelled",
        };
        Err(ToolOutput::ok(json!({"status": status})))
    }
}

fn database_error(tool: &str, error: sea_orm::DbErr) -> ToolOutput {
    tracing::error!("{tool} failed: {error:#}");
    ToolOutput::error("cannot update or read schedules; check the node's database and try again")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Registry;
    use async_trait::async_trait;
    use fronde_protocol::{Outcome, RequestId};
    use fronde_requests::{Journal, Redactor, Requests};
    use sea_orm::ActiveModelTrait;
    use tokio::sync::mpsc;

    struct Shown(mpsc::UnboundedSender<(RequestId, Option<String>)>);

    /// The value that the journal holds.
    const HELD: &str = "canary-held";
    /// A held value that a cron rule can hold.
    const HELD_IN_RULE: &str = "17 * * 3";

    #[async_trait]
    impl Journal for Shown {
        async fn redactor(&self, _: &Caller) -> Redactor {
            Box::new(|text: &str| {
                text.replace(HELD, "<secret>")
                    .replace(HELD_IN_RULE, "<secret>")
            })
        }

        async fn announce(
            &self,
            _topic: &str,
            id: RequestId,
            _card: &Card,
            caller: &Caller,
        ) -> anyhow::Result<u64> {
            let _ = self.0.send((id, caller.from().map(str::to_owned)));
            Ok(id)
        }

        async fn close(
            &self,
            _topic: &str,
            _id: RequestId,
            _outcome: &Outcome,
            _by: Option<&str>,
        ) -> anyhow::Result<()> {
            Ok(())
        }
    }

    /// The schedule tools of a node with these `[accounts]`, and the cards they show.
    async fn node(
        dir: &std::path::Path,
        accounts: &str,
    ) -> (
        DatabaseConnection,
        Arc<Requests>,
        Arc<Registry>,
        mpsc::UnboundedReceiver<(RequestId, Option<String>)>,
    ) {
        let db = fronde_db::open(dir).await.unwrap();
        let (send, shown) = mpsc::unbounded_channel();
        let requests = Requests::open(db.clone(), Arc::new(Shown(send)))
            .await
            .unwrap();
        let config: Config = toml::from_str(&format!(
            "[server]\ntoken = {{ env = \"TEST_TOKEN\" }}\n[data]\ndir = {dir:?}\ntimezone = \"Europe/Paris\"\n{accounts}",
        ))
        .unwrap();
        let registry = Arc::new(Registry::new());
        let tools = tools(
            db.clone(),
            &config,
            Asking {
                requests: requests.clone(),
                threads: None,
            },
        );
        assert_eq!(registry.replace_source("hub", tools), 3);
        (db, requests, registry, shown)
    }

    fn client() -> CallContext {
        CallContext {
            caller: Caller::Mcp("Agenda".into()),
            topic: "conversation".into(),
            turn: None,
            cancelled: tokio_util::sync::CancellationToken::new(),
        }
    }

    #[tokio::test]
    async fn proposal_refuses_an_owner_only_provider() {
        const REFUSAL: &str = "Antigravity only runs turns started by the owner. Set provider to claude, codex or opencode.";
        for (accounts, provider) in [
            ("", Some("agy")),
            // The default provider, which a proposal without `provider` takes.
            ("[accounts.google]\nprovider = \"agy\"\n", None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (db, _requests, registry, mut shown) = node(dir.path(), accounts).await;
            let mut proposal = json!({"title": "Revue", "rule": "0 9 * * 1", "task": "Lis"});
            if let Some(provider) = provider {
                proposal["provider"] = provider.into();
            }
            let out = tokio::time::timeout(
                Duration::from_secs(10),
                registry.call_as(&client(), PROPOSE, proposal),
            )
            .await
            .expect("the refusal should not wait for approval");
            assert!(out.is_error, "{}", out.to_text());
            assert_eq!(out.value.as_str(), Some(REFUSAL));
            assert!(shown.try_recv().is_err(), "no card");
            assert_eq!(schedules::Entity::find().all(&db).await.unwrap(), []);
        }
    }

    /// The approval saves the title, the task and the rule: no card hides a part of them.
    #[tokio::test]
    async fn proposal_refuses_a_held_value() {
        let dir = tempfile::tempdir().unwrap();
        let (db, _requests, registry, mut shown) =
            node(dir.path(), "[accounts.work]\nprovider = \"claude\"\n").await;
        for (title, rule, task) in [
            (HELD, "0 8 * * 2", "Lis"),
            ("Revue", "0 8 * * 2", HELD),
            ("Revue", "0 17 * * 3", "Lis"),
        ] {
            let proposal = json!({"title": title, "rule": rule, "task": task});
            let out = tokio::time::timeout(
                Duration::from_secs(10),
                registry.call_as(&client(), PROPOSE, proposal),
            )
            .await
            .expect("the refusal should not wait for approval");
            assert!(out.is_error, "{}", out.to_text());
            assert!(
                out.to_text().contains("holds a secret"),
                "{}",
                out.to_text()
            );
            assert!(!out.to_text().contains("canary"), "{}", out.to_text());
        }
        assert!(shown.try_recv().is_err(), "no card");
        assert_eq!(schedules::Entity::find().all(&db).await.unwrap(), []);
    }

    #[tokio::test]
    async fn proposal_refuses_a_provider_without_an_account() {
        let dir = tempfile::tempdir().unwrap();
        let (db, _requests, registry, mut shown) =
            node(dir.path(), "[accounts.google]\nprovider = \"agy\"\n").await;
        let proposal =
            json!({"title": "Revue", "rule": "0 9 * * 1", "task": "Lis", "provider": "codex"});
        let out = tokio::time::timeout(
            Duration::from_secs(10),
            registry.call_as(&client(), PROPOSE, proposal),
        )
        .await
        .expect("the refusal should not wait for approval");
        assert!(out.is_error, "{}", out.to_text());
        assert!(
            out.to_text()
                .contains("provider codex has no account on this node"),
            "{}",
            out.to_text()
        );
        assert!(shown.try_recv().is_err(), "no card");
        assert_eq!(schedules::Entity::find().all(&db).await.unwrap(), []);
    }

    #[tokio::test]
    async fn proposal_without_provider_takes_the_nodes_provider() {
        let dir = tempfile::tempdir().unwrap();
        let (_db, requests, registry, mut shown) =
            node(dir.path(), "[accounts.work]\nprovider = \"codex\"\n").await;
        let call = tokio::spawn(async move {
            let proposal = json!({"title": "Revue", "rule": "0 9 * * 1", "task": "Lis"});
            registry.call_as(&client(), PROPOSE, proposal).await
        });
        let (id, _) = tokio::time::timeout(Duration::from_secs(10), shown.recv())
            .await
            .unwrap()
            .unwrap();
        let answer = Response::Form {
            values: Default::default(),
        };
        requests.answer(id, answer, "alix").await.unwrap();
        let out = tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .unwrap()
            .unwrap();
        assert!(!out.is_error, "{}", out.to_text());
        assert_eq!(out.value["schedule"]["provider"], "codex");
    }

    async fn saved_schedule(db: &DatabaseConnection) -> schedules::Model {
        schedules::ActiveModel {
            title: Set("Bilan".into()),
            task: Set("Fais le bilan".into()),
            rule: Set("0 9 * * 1".into()),
            provider: Set("claude".into()),
            account: Set(None),
            created_at: Set(Utc::now()),
            last_run: Set(None),
            next_run: Set(Utc::now()),
            enabled: Set(true),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_paused_schedule_lists_no_next_run() {
        let dir = tempfile::tempdir().unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let row = saved_schedule(&db).await;
        crate::schedules::set_enabled(&db, row.id, false, chrono_tz::Europe::Paris)
            .await
            .unwrap();
        db.close().await.unwrap();

        let (db, _requests, registry, _shown) = node(dir.path(), "").await;
        assert!(
            crate::schedules::due(&db, Utc::now())
                .await
                .unwrap()
                .is_empty()
        );
        let out = registry
            .call_as(&client(), "schedules_list", json!({}))
            .await;
        assert!(!out.is_error, "{}", out.to_text());
        let mut expected = json!(row);
        expected["enabled"] = json!(false);
        expected["next_run"] = json!(null);
        assert_eq!(out.value, json!([expected]));
    }

    #[tokio::test]
    async fn approval_refuses_invalid_client_names() {
        let dir = tempfile::tempdir().unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let (send, mut shown) = mpsc::unbounded_channel();
        let requests = Requests::open(db.clone(), Arc::new(Shown(send)))
            .await
            .unwrap();
        let config: Config = toml::from_str(&format!(
            "[server]\ntoken = {{ env = \"TEST_TOKEN\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\n",
            dir.path()
        ))
        .unwrap();
        let registry = Arc::new(Registry::new());
        let tools = tools(
            db.clone(),
            &config,
            Asking {
                requests: requests.clone(),
                threads: None,
            },
        );
        assert_eq!(registry.replace_source("hub", tools), 3);

        let existing = saved_schedule(&db).await;

        let proposal = json!({
            "title": "Revue",
            "rule": "0 9 * * 1",
            "task": "Lis les notes"
        });
        let removal = json!({"id": existing.id});
        for (name, expected) in [
            (
                "Fronde",
                "your MCP client's name \"Fronde\" is Fronde's own",
            ),
            ("fronde ", "is Fronde's own"),
            ("ASSISTANT", "is Fronde's own"),
            ("assistant", "is Fronde's own"),
            (
                "Un client au nom vraiment beaucoup trop long",
                "too long for the card",
            ),
            ("A\u{1f}genda", "control character U+001F"),
        ] {
            let context = CallContext {
                caller: Caller::Mcp(name.into()),
                topic: "conversation".into(),
                turn: None,
                cancelled: tokio_util::sync::CancellationToken::new(),
            };
            for (tool, args) in [(PROPOSE, proposal.clone()), (REMOVE, removal.clone())] {
                let out = tokio::time::timeout(
                    Duration::from_secs(10),
                    registry.call_as(&context, tool, args),
                )
                .await
                .expect("an invalid name should be refused without waiting for approval");
                assert!(out.is_error, "{tool} / {name}: {}", out.to_text());
                let text = out.value.as_str().unwrap();
                assert!(text.contains(expected), "{tool} / {name}: {text}");
                assert!(
                    text.contains("connect with a clientInfo.name of 1 to 40 characters"),
                    "{text}"
                );
            }
        }
        assert!(shown.try_recv().is_err(), "no card for any of them");

        // An allowed name opens the approval card under that name.
        let context = CallContext {
            caller: Caller::Mcp("Agenda".into()),
            topic: "conversation".into(),
            turn: None,
            cancelled: tokio_util::sync::CancellationToken::new(),
        };
        let call = tokio::spawn({
            let registry = registry.clone();
            async move { registry.call_as(&context, PROPOSE, proposal).await }
        });
        let (id, from) = tokio::time::timeout(Duration::from_secs(10), shown.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(from.as_deref(), Some("Agenda"));
        assert!(requests.cancel(id).await.unwrap());
        let out = tokio::time::timeout(Duration::from_secs(10), call)
            .await
            .unwrap()
            .unwrap();
        assert!(!out.is_error, "{}", out.to_text());
        assert_eq!(out.value["status"], "cancelled");
    }
}
