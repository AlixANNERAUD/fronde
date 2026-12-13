//! Test-only preflight for an explicit model and effort. The owner send path still logs its
//! message before it runs a turn, so putting a second setter in run_turn would be too late.

use super::*;
use crate::attachments::{Attachments, Picked};
use crate::fake::{FAKE_SESSION_ID, FakeHandle, FakeScript, fake_agent};
use crate::log::Event;
use crate::threads::Threads;
use agent_client_protocol::JsonRpcMessage;
use anyhow::ensure;
use serde_json::{Value, json};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);
const THREAD: ThreadId = ThreadId::MAIN;
const MODEL: &str = "fake-large";
const LEVEL: &str = "vendor/2";
const EFFORT: &str = "reasoning-v2";

struct Selection {
    connection: Weak<Mutex<Vec<SessionConfigOption>>>,
    invalidated: CancellationToken,
    session: SessionId,
    model: String,
    effort: Option<(&'static str, &'static str)>,
}

fn pick(client: &AgentClient) -> Selection {
    Selection {
        connection: Arc::downgrade(&client.config),
        invalidated: CancellationToken::new(),
        session: client.session_id.clone(),
        model: MODEL.into(),
        effort: Some((EFFORT, LEVEL)),
    }
}

// Consuming the client makes a failed or cancelled transition retire the connection. A
// resumed session can reuse its ID, but never the config cell allocated by Connection::start.
async fn preflight(client: AgentClient, pick: &Selection) -> anyhow::Result<AgentClient> {
    ensure!(
        pick.connection.ptr_eq(&Arc::downgrade(&client.config))
            && pick.session == client.session_id,
        "stale session"
    );
    tokio::select! {
        biased;
        () = pick.invalidated.cancelled() => bail!("selection cancelled"),
        result = configure(&client, pick) => result?,
    }
    ensure!(!pick.invalidated.is_cancelled(), "selection cancelled");
    Ok(client)
}

async fn configure(client: &AgentClient, pick: &Selection) -> anyhow::Result<()> {
    use SessionConfigOptionCategory::{Model, ThoughtLevel};
    let Some((effort, level)) = pick.effort else {
        return client.set_model(&pick.model).await;
    };
    let initial = client.config_options();
    let (model, _, _) = model_option(&initial).context("no model selector")?;
    offered(&initial, Model, &model, &pick.model)?;
    let first = set(client, &model, &pick.model).await?;
    ensure!(
        offered(&first, Model, &model, &pick.model)? == pick.model,
        "model not confirmed"
    );
    // The effort menu is model-dependent. Never send an ID from the previous menu.
    offered(&first, ThoughtLevel, effort, level)?;
    ensure!(
        !pick.invalidated.is_cancelled() && client.config_options() == initial,
        "stale configuration"
    );
    let last = set(client, effort, level).await?;
    ensure!(
        offered(&last, Model, &model, &pick.model)? == pick.model
            && offered(&last, ThoughtLevel, effort, level)? == level,
        "pair not confirmed"
    );
    let mut current = lock(&client.config);
    ensure!(*current == initial, "stale configuration");
    *current = last;
    Ok(())
}

// The SDK skips malformed entries in a typed set response and inside groups. Read the
// raw result of the same typed request so a broken second entry cannot hide a collision.
async fn set(
    client: &AgentClient,
    id: &str,
    value: &str,
) -> anyhow::Result<Vec<SessionConfigOption>> {
    let request =
        SetSessionConfigOptionRequest::new(client.session_id.clone(), id.to_owned(), value);
    let response = client
        .connection
        .send_request(request.to_untyped_message()?)
        .block_task()
        .await
        .map_err(|_| anyhow!("configuration refused"))?;
    let raw = &response["configOptions"];
    let options: Vec<SessionConfigOption> = serde_json::from_value(raw.clone())?;
    for (i, option) in options.iter().enumerate() {
        if let SessionConfigKind::Select(select) = &option.kind
            && let SessionConfigSelectOptions::Grouped(groups) = &select.options
        {
            for (j, group) in groups.iter().enumerate() {
                let values = raw[i]["options"][j]["options"]
                    .as_array()
                    .context("missing values")?;
                ensure!(
                    values.len() == group.options.len(),
                    "malformed grouped value"
                );
            }
        }
    }
    Ok(options)
}

// Only exact, unique IDs count. Names are display text, even when two of them are identical.
fn offered<'a>(
    options: &'a [SessionConfigOption],
    category: SessionConfigOptionCategory,
    id: &str,
    value: &str,
) -> anyhow::Result<&'a str> {
    let mut matching = options
        .iter()
        .filter(|o| o.id.0.as_ref() == id || o.category.as_ref() == Some(&category));
    let option = matching.next().context("missing selector")?;
    ensure!(
        !id.is_empty()
            && option.id.0.as_ref() == id
            && matching.next().is_none()
            && option.category.as_ref() == Some(&category),
        "ambiguous selector"
    );
    let SessionConfigKind::Select(select) = &option.kind else {
        bail!("not a selector")
    };
    let values: Vec<_> = match &select.options {
        SessionConfigSelectOptions::Ungrouped(values) => values.iter().collect(),
        SessionConfigSelectOptions::Grouped(groups) => {
            groups.iter().flat_map(|group| &group.options).collect()
        }
        _ => bail!("unknown selector"),
    };
    let mut ids = std::collections::HashSet::new();
    for choice in values {
        ensure!(
            !choice.value.0.is_empty() && ids.insert(choice.value.0.as_ref()),
            "ambiguous value"
        );
    }
    let current = select.current_value.0.as_ref();
    ensure!(
        ids.contains(value) && ids.contains(current),
        "value not offered"
    );
    Ok(current)
}

fn spec() -> AgentSpec {
    AgentSpec {
        thread: THREAD,
        provider: &Provider::CLAUDE,
        command: vec![],
        env: vec![],
        cwd: "/srv/fronde/agent".into(),
        read_only_workspace: false,
        home: "/srv/fronde/home".into(),
        write: vec![],
        read: vec![],
        hub_url: "http://127.0.0.1:7878/mcp".into(),
        hub_token: "test-token".into(),
        oauth_token: None,
        secret_env: vec![],
        system_prompt: "Test".into(),
        usage: None,
        account: Some("claude".into()),
        held: Default::default(),
    }
}

async fn connect(replies: Vec<Option<Value>>) -> (AgentClient, FakeHandle) {
    resume(replies, None).await
}

async fn resume(
    replies: Vec<Option<Value>>,
    saved_model: Option<Arc<Mutex<String>>>,
) -> (AgentClient, FakeHandle) {
    let (transport, handle) = fake_agent(FakeScript {
        saved_model,
        models: true,
        images: true,
        resume: true,
        config_replies: replies,
        ..Default::default()
    });
    let (tx, _rx) = mpsc::unbounded_channel();
    let spec = spec();
    let client = AgentClient::connect(transport, &spec, Some(FAKE_SESSION_ID.into()), tx);
    let client = timeout(WAIT, client).await.unwrap().unwrap();
    (client, handle)
}

// The new model exposes an option not present on resume. Labels deliberately collide.
fn reply(model: &str, level: &str) -> Value {
    json!({"configOptions": [
        {"id":"model", "category":"model", "type":"select", "name":"Model", "currentValue":model,
         "options":[{"value":"fake-small","name":"Small"}, {"value":"fake-large","name":"Large"}]},
        {"id":"reasoning-v2", "category":"thought_level", "type":"select", "name":"Effort",
         "currentValue":level, "options":[{"group":"levels", "name":"Levels", "options":[
             {"value":"vendor/1", "name":"Max"}, {"value":"vendor/2", "name":"Max"}
         ]}]}
    ]})
}

struct Draft {
    threads: Arc<Threads>,
    db: fronde_db::DatabaseConnection,
    files: Picked,
    dir: tempfile::TempDir,
}

impl Draft {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let threads = Threads::open(
            db.clone(),
            dir.path(),
            spec(),
            Arc::new(|_, _, _| panic!("only the in-process peer may run")),
        )
        .await
        .unwrap();
        threads.set_model(THREAD, Some("fake-small")).await.unwrap();
        let body = futures::stream::iter([Ok::<_, std::convert::Infallible>(
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
        )]);
        let file = threads
            .attachments()
            .upload("owner", "draft.png", 1024, body)
            .await
            .unwrap();
        let files = Picked {
            owner: "owner".into(),
            ids: vec![file.id],
        };
        Self {
            threads,
            db,
            files,
            dir,
        }
    }

    // One idle owner in this fixture. This doesn't reserve a live Assistant turn.
    async fn submit(
        &self,
        client: AgentClient,
        pick: &Selection,
    ) -> anyhow::Result<Vec<SessionConfigOption>> {
        let client = timeout(WAIT, preflight(client, pick))
            .await
            .expect("preflight timed out")?;
        let entry = self
            .threads
            .main()
            .log()
            .append_user("draft".into(), None, THREAD, self.files.clone(), None)
            .await?
            .unwrap();
        self.threads.set_model(THREAD, Some(&pick.model)).await?;
        let Event::User {
            text, attachments, ..
        } = entry.event
        else {
            unreachable!()
        };
        let blocks = self
            .threads
            .attachments()
            .prompt_blocks(&attachments, client.accepts_images(), self.dir.path())
            .await?;
        assert_eq!(
            timeout(WAIT, client.prompt_with(&text, blocks))
                .await
                .unwrap()?,
            TurnEnd::Done
        );
        Ok(client.config_options())
    }

    async fn saved_model(&self) -> Option<String> {
        self.threads.existing(THREAD).await.unwrap().model
    }

    async fn untouched(&self, handle: &FakeHandle) {
        let record = handle.record();
        assert!(record.prompts.is_empty() && record.blocks.is_empty());
        assert_eq!(self.threads.main().log().last_seq(), 0);
        assert_eq!(self.saved_model().await.as_deref(), Some("fake-small"));
        assert_eq!(
            Attachments::check(&self.db, &self.files).await.unwrap()[0].id,
            self.files.ids[0]
        );
        timeout(WAIT, async {
            while !handle.record().closed {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the uncertain session was not retired");
    }
}

// A typed fake responder can itself filter invalid entries before the client sees them.
#[tokio::test]
async fn scripted_wire_preserves_invalid_options_and_group_members() {
    let mut result = reply(MODEL, LEVEL);
    result["configOptions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": EFFORT}));
    result["configOptions"][1]["options"][0]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({"value": LEVEL}));
    let (client, _) = connect(vec![Some(result.clone())]).await;
    let request = SetSessionConfigOptionRequest::new(client.session_id.clone(), "model", MODEL);
    let response = client
        .connection
        .send_request(request.to_untyped_message().unwrap());
    let raw = timeout(WAIT, response.block_task()).await.unwrap().unwrap();
    assert_eq!(raw, result);
}

#[tokio::test]
async fn both_ids_must_survive_the_second_reply_before_claim_and_prompt() {
    let draft = Draft::new().await;
    let (client, handle) = connect(vec![
        Some(reply(MODEL, "vendor/1")),
        Some(reply(MODEL, LEVEL)),
    ])
    .await;
    let requested = pick(&client);
    let actual = draft.submit(client, &requested).await.unwrap();
    let record = handle.record();
    assert_eq!(
        record.config_sets,
        [
            ("model".into(), MODEL.into()),
            (EFFORT.into(), LEVEL.into())
        ]
    );
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        reply(MODEL, LEVEL)["configOptions"]
    );
    assert_eq!(record.prompts, ["draft"]);
    assert!(matches!(
        record.blocks[0].as_slice(),
        [ContentBlock::Text(_), ContentBlock::Image(_)]
    ));
    assert_eq!(draft.threads.main().log().last_seq(), 1);
    assert_eq!(draft.saved_model().await.as_deref(), Some(MODEL));
    assert!(
        Attachments::check(&draft.db, &draft.files)
            .await
            .unwrap_err()
            .is::<crate::attachments::Unavailable>()
    );
}

#[tokio::test]
async fn no_requested_effort_keeps_the_providers_default() {
    let draft = Draft::new().await;
    let (client, handle) = connect(vec![Some(reply(MODEL, "vendor/1"))]).await;
    let requested = Selection {
        effort: None,
        ..pick(&client)
    };
    let actual = draft.submit(client, &requested).await.unwrap();
    let record = handle.record();
    assert_eq!(record.config_sets, [("model".into(), MODEL.into())]);
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        reply(MODEL, "vendor/1")["configOptions"]
    );
    assert_eq!(record.prompts, ["draft"]);
}

#[tokio::test]
async fn partial_or_unconfirmed_replies_leave_the_same_upload_available_for_retry() {
    let draft = Draft::new().await;
    let first = reply(MODEL, "vendor/1");
    let last = reply(MODEL, LEVEL);
    let mut missing = first.clone();
    missing["configOptions"].as_array_mut().unwrap().pop();
    let mut same_label = first.clone();
    same_label["configOptions"][1]["options"][0]["options"][1]["value"] = json!("Max");
    let mut rebound = last.clone();
    rebound["configOptions"][1]["id"] = json!("another-effort");
    let mut wrong_kind = first.clone();
    wrong_kind["configOptions"][1]["category"] = json!("mode");
    let mut ambiguous = first.clone();
    ambiguous["configOptions"]
        .as_array_mut()
        .unwrap()
        .push(first["configOptions"][1].clone());
    let mut duplicate_value = first.clone();
    duplicate_value["configOptions"][1]["options"][0]["options"][0]["value"] = json!(LEVEL);
    let mut malformed_option = first.clone();
    malformed_option["configOptions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": EFFORT}));
    let mut malformed_value = last.clone();
    malformed_value["configOptions"][1]["options"][0]["options"]
        .as_array_mut()
        .unwrap()
        .push(json!({"value":LEVEL}));
    let mut unlisted = last.clone();
    unlisted["configOptions"][1]["options"][0]["options"]
        .as_array_mut()
        .unwrap()
        .pop();
    for (case, (before, after, sets)) in [
        (reply("fake-small", "vendor/1"), last.clone(), 1),
        (missing, last.clone(), 1),
        (same_label, last.clone(), 1),
        (wrong_kind, last.clone(), 1),
        (ambiguous, last.clone(), 1),
        (duplicate_value, last.clone(), 1),
        (malformed_option, last.clone(), 1),
        (first.clone(), malformed_value, 2),
        (first.clone(), reply(MODEL, "vendor/1"), 2),
        (first.clone(), reply("fake-small", LEVEL), 2),
        (first.clone(), rebound, 2),
        (first.clone(), unlisted, 2),
    ]
    .into_iter()
    .enumerate()
    {
        let (client, handle) = connect(vec![Some(before), Some(after)]).await;
        let requested = pick(&client);
        let sent = draft.submit(client, &requested).await;
        assert!(sent.is_err(), "accepted invalid reply {case}");
        draft.untouched(&handle).await;
        assert_eq!(handle.record().config_sets.len(), sets, "reply {case}");
    }
    let (client, handle) = connect(vec![Some(first), Some(last)]).await;
    let requested = pick(&client);
    draft.submit(client, &requested).await.unwrap();
    assert_eq!(handle.record().prompts, ["draft"]);
}

#[tokio::test]
async fn resuming_the_same_session_id_does_not_revalidate_an_old_choice() {
    let draft = Draft::new().await;
    let (old, _) = connect(vec![]).await;
    let stale = pick(&old);
    drop(old);
    let (client, handle) = connect(vec![]).await;
    assert_eq!(client.session_id(), &*stale.session.0);
    let sent = draft.submit(client, &stale).await;
    draft.untouched(&handle).await;
    assert!(sent.is_err() && handle.record().config_sets.is_empty());
}

#[tokio::test]
async fn another_session_or_unoffered_model_is_rejected_before_any_model_change() {
    let draft = Draft::new().await;
    for (session, model) in [("other-session", MODEL), (FAKE_SESSION_ID, "retired")] {
        let (client, handle) = connect(vec![]).await;
        let requested = Selection {
            session: SessionId::new(session),
            model: model.into(),
            ..pick(&client)
        };
        let sent = draft.submit(client, &requested).await;
        draft.untouched(&handle).await;
        assert!(sent.is_err() && handle.record().config_sets.is_empty());
    }
}

#[tokio::test]
async fn cancellation_while_waiting_for_effort_retires_the_changed_session() {
    let draft = Draft::new().await;
    let (client, handle) = connect(vec![Some(reply(MODEL, "vendor/1")), None]).await;
    let requested = pick(&client);
    let interrupt = async {
        while handle.record().config_sets.len() < 2 {
            tokio::task::yield_now().await;
        }
        requested.invalidated.cancel();
    };
    let send = draft.submit(client, &requested);
    tokio::pin!(send);
    tokio::select! {
        result = &mut send => panic!("submission ended before the effort reply: {result:?}"),
        () = interrupt => {}
    }
    let sent = send.await;
    draft.untouched(&handle).await;
    assert!(sent.is_err());
}

#[tokio::test]
async fn an_explicit_keep_current_retry_confirms_the_saved_model_on_resume() {
    let draft = Draft::new().await;
    let saved = Arc::new(Mutex::new("fake-small".into()));
    let (client, handle) = resume(vec![Some(reply(MODEL, "vendor/1"))], Some(saved.clone())).await;
    let requested = pick(&client);
    let sent = draft.submit(client, &requested).await;
    draft.untouched(&handle).await;
    assert!(sent.is_err());
    assert_eq!(handle.record().config_sets.len(), 2);

    // The adapter saved the first change before refusing the second. Dropping it was not rollback.
    let (client, next) = resume(vec![], Some(saved)).await;
    assert_eq!(client.current_model().as_deref(), Some(MODEL));
    let keep = Selection {
        model: draft.saved_model().await.unwrap(),
        effort: None,
        ..pick(&client)
    };
    draft.submit(client, &keep).await.unwrap();
    assert_eq!(
        next.record().config_sets,
        [("model".into(), "fake-small".into())]
    );
    assert_eq!(next.record().prompt_models, ["fake-small"]);
}
