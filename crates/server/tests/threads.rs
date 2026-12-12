//! Each thread's agent has its own hub identity: the token its process was given, and nothing
//! else, names the thread to `/mcp`; it dies with the process.

use fronde::thread_control::ThreadBridge;
use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::{Assistant, Connector};
use fronde_agent::fake::{FakeHandle, FakeScript, fake_agent, text_chunk};
use fronde_agent::log::Event;
use fronde_agent::threads::{Budget, Limits, StartedBy, ThreadId, Threads, thread_dirs};
use fronde_db::master_key::Backends;
use fronde_db::secret_store::{EphemeralScope, Kept, Lifetime, SecretStore};
use fronde_hub::Hub;
use fronde_hub::threads::ThreadControl;
use fronde_hub::tools::{CallContext, Registry, ToolOutput, typed_tool_with_context};
use fronde_protocol::{
    Card, ChoiceAnswer, Keep, Organization, Outcome, RequestId, Response, SecretValue, TurnOutcome,
};
use fronde_requests::{Caller, CardSecrets, Journal, Requests};
use reqwest::header::{HeaderName, HeaderValue};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ClientConfig, Implementation};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::timeout;

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const WAIT: Duration = Duration::from_secs(60);
const CANARY: &str = "canary-thread-secret-51c2aa";

type Client = RunningService<rmcp::RoleClient, ClientConfig>;

/// Each agent start's thread, account and the token its sign-in read, in order.
type SignIns = Arc<Mutex<Vec<(ThreadId, String, Option<String>)>>>;

/// A hub served behind the real gate, with the threads of a data directory whose agents are fake,
/// and two test tools: `test_whoami`, which returns its call's context, and `test_take_secret`,
/// which takes an ephemeral secret for its caller.
struct Bench {
    addr: SocketAddr,
    threads: Arc<Threads>,
    requests: Arc<Requests>,
    /// The requests' journal: the threads, a step held when the test asks.
    journal: Arc<HeldJournal>,
    /// The hub's tools, called as the gate would with a context the test makes.
    registry: Arc<Registry>,
    /// Each agent start's thread and hub token, in order.
    starts: Arc<Mutex<Vec<(ThreadId, String)>>>,
    /// Each agent start's fake agent, in order.
    fakes: Arc<Mutex<Vec<FakeHandle>>>,
    /// Each agent start's spec, in order.
    specs: Arc<Mutex<Vec<AgentSpec>>>,
    /// Each agent start's thread, account and the token its sign-in read, in order.
    sign_ins: SignIns,
    /// Every token value an account's reader gave, in order, whoever read it.
    reads: Arc<Mutex<Vec<String>>>,
    /// Releases the turns the fake agents hold open.
    gate: Arc<Notify>,
    /// The data directory.
    data: std::path::PathBuf,
    /// The usage readings the threads decide background work from: none until a test records
    /// one.
    usage: Arc<fronde_agent::usage::UsageBook>,
    _dir: tempfile::TempDir,
}

/// The token of the default account, `claude`.
const ALIX_TOKEN: &str = "token-of-alix";
/// The token of the second account, `work`.
const WORK_TOKEN: &str = "token-of-work";

/// A sign-in that reads `value`, as an account's token reads, each read kept in `reads`.
fn counted_reading(
    reads: &Arc<Mutex<Vec<String>>>,
    value: &'static str,
) -> fronde_agent::acp::OauthToken {
    let reads = reads.clone();
    fronde_agent::acp::oauth_token(move || {
        reads.lock().unwrap().push(value.to_owned());
        async move { Ok(SecretString::from(value)) }
    })
}

async fn bench(script: FakeScript) -> Bench {
    bench_with(script, None, Budget::default()).await
}

/// [`bench`], sub-agents playing `child` when given, at most `budget.max_running` agents at
/// once. Two accounts: `claude`, the default, and `work`, which a thread runs on when picked.
async fn bench_with(script: FakeScript, child: Option<FakeScript>, budget: Budget) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let config: fronde_hub::config::Config = toml::from_str(&format!(
        "[server]\ntoken = {{ env = \"UNUSED\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\nuser = \"alix\"\n[memory]\ngit = false\n[secrets]\nbackend = \"file\"\nmaster_key = {{ file = {:?} }}\n",
        data.display().to_string(),
        dir.path().join("master.key").display().to_string(),
    ))
    .unwrap();
    fronde_hub::private::prepare_data_dir(&data).unwrap();
    let db = fronde_db::open(&data).await.unwrap();
    let starts: Arc<Mutex<Vec<(ThreadId, String)>>> = Arc::default();
    let fakes: Arc<Mutex<Vec<FakeHandle>>> = Arc::default();
    let specs: Arc<Mutex<Vec<AgentSpec>>> = Arc::default();
    let sign_ins: SignIns = Arc::default();
    let connector: Connector = Arc::new({
        let (starts, fakes, specs) = (starts.clone(), fakes.clone(), specs.clone());
        let sign_ins = sign_ins.clone();
        move |spec: &AgentSpec, resume, events| {
            starts
                .lock()
                .unwrap()
                .push((spec.thread, spec.hub_token.expose_secret().to_owned()));
            specs.lock().unwrap().push(spec.clone());
            // A sub-agent is told it is one in its system prompt.
            let script = match &child {
                Some(child) if spec.system_prompt.contains("sub-agent") => child.clone(),
                _ => script.clone(),
            };
            let (spec, fakes, sign_ins) = (spec.clone(), fakes.clone(), sign_ins.clone());
            Box::pin(async move {
                // What the agent's sign-in variable would hold.
                let token = match &spec.oauth_token {
                    Some(read) => Some(read().await?.expose_secret().to_owned()),
                    None => None,
                };
                sign_ins.lock().unwrap().push((
                    spec.thread,
                    spec.account.clone().unwrap_or_default(),
                    token,
                ));
                let (transport, handle) = fake_agent(script);
                fakes.lock().unwrap().push(handle);
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    let main = thread_dirs(&data, ThreadId::MAIN);
    let usage = fronde_agent::usage::UsageBook::in_memory();
    let spec = AgentSpec {
        thread: ThreadId::MAIN,
        provider: &fronde_agent::provider::Provider::CLAUDE,
        command: vec!["claude-agent-acp".into()],
        env: Vec::new(),
        cwd: main.work,
        read_only_workspace: false,
        home: main.home,
        hub_url: "http://127.0.0.1:1/mcp".into(),
        hub_token: SecretString::from(String::new()),
        oauth_token: None,
        secret_env: Vec::new(),
        system_prompt: String::new(),
        usage: Some(usage.clone()),
        account: Some("claude".into()),
        write: Vec::new(),
        read: Vec::new(),
        held: Default::default(),
    };
    // The default account keeps the legacy name, which the usage readings stored before
    // accounts have.
    let reads: Arc<Mutex<Vec<String>>> = Arc::default();
    let mut accounts = fronde_agent::threads::Accounts::default();
    for (account, token) in [("claude", ALIX_TOKEN), ("work", WORK_TOKEN)] {
        accounts.insert(fronde_agent::threads::Binding {
            account: account.into(),
            provider: "claude".into(),
            token: Some(counted_reading(&reads, token)),
        });
    }
    accounts.insert(fronde_agent::threads::Binding {
        account: "other".into(),
        provider: "codex".into(),
        token: None,
    });
    accounts.set_default("claude", "claude");
    let threads = Threads::open_accounts(db.clone(), &data, spec, connector, accounts, budget)
        .await
        .unwrap();
    let secrets = Arc::new(SecretStore::new(
        db.clone(),
        Backends::file(dir.path().join("master.key")),
    ));
    let store = CardSecrets::new(secrets.clone());
    let journal = Arc::new(HeldJournal {
        threads: threads.clone(),
        hold: Mutex::default(),
        reached: Notify::new(),
    });
    let requests = Requests::open_with(db.clone(), journal.clone(), Some(store))
        .await
        .unwrap();
    threads.set_requests(&requests).await;
    let control: Arc<dyn ThreadControl> = Arc::new(ThreadBridge(threads.clone()));
    let integrations: Arc<dyn fronde_hub::integrations::Integrations> =
        Arc::new(fronde::integrations::Shipped::new(&config, db.clone()).unwrap());
    let hub = Hub::start(
        config,
        db,
        vec![],
        Some(requests.clone()),
        Some(control),
        Some(integrations),
    )
    .await
    .unwrap();
    let (def, handler) = typed_tool_with_context(
        "test_whoami",
        "Who calls.",
        false,
        |context: CallContext, _: Value| async move {
            ToolOutput::ok(json!({
                "caller": context.caller.id(),
                "topic": context.topic,
                "turn": context.turn,
            }))
        },
    );
    hub.registry.register(def, handler).unwrap();
    let (def, handler) = typed_tool_with_context("test_take_secret", "Takes a secret.", false, {
        let secrets = secrets.clone();
        move |context: CallContext, args: Value| {
            let taken = args["secret_ref"]
                .as_str()
                .map(|reference| secrets.take(reference, &context.secret_scope()));
            async move {
                match taken {
                    Some(Ok(value)) => {
                        ToolOutput::ok(json!({"same": value.expose_secret() == CANARY}))
                    }
                    Some(Err(error)) => ToolOutput::error(error.to_string()),
                    None => ToolOutput::error("no secret_ref"),
                }
            }
        }
    });
    hub.registry.register(def, handler).unwrap();
    let registry = hub.registry.clone();
    let app = fronde::router(
        Arc::new(hub),
        SecretString::from(TOKEN),
        Some(threads.clone()),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Bench {
        addr,
        threads,
        requests,
        journal,
        registry,
        starts,
        fakes,
        specs,
        sign_ins,
        reads,
        gate: Arc::new(Notify::new()),
        data,
        usage,
        _dir: dir,
    }
}

/// A step of the requests' journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Announce,
    Close,
}

/// The threads as the requests' journal, the next step of a kind held when the test asks: it
/// sees what happens while a card is being shown or closed.
struct HeldJournal {
    threads: Arc<Threads>,
    /// The next step of this kind waits for the notify.
    hold: Mutex<Option<(Step, Arc<Notify>)>>,
    /// Told when a held step is reached.
    reached: Notify,
}

impl HeldJournal {
    /// Holds the next `step` until the returned notify is told once.
    fn hold(&self, step: Step) -> Arc<Notify> {
        let gate = Arc::new(Notify::new());
        *self.hold.lock().unwrap() = Some((step, gate.clone()));
        gate
    }

    /// Returns once a held step is reached.
    async fn reached(&self) {
        timeout(WAIT, self.reached.notified())
            .await
            .expect("the held step was never reached");
    }

    async fn pass(&self, step: Step) {
        let gate = {
            let mut hold = self.hold.lock().unwrap();
            match &*hold {
                Some((held, _)) if *held == step => hold.take().map(|(_, gate)| gate),
                _ => None,
            }
        };
        if let Some(gate) = gate {
            self.reached.notify_one();
            gate.notified().await;
        }
    }
}

#[async_trait::async_trait]
impl Journal for HeldJournal {
    async fn announce(
        &self,
        topic: &str,
        id: RequestId,
        card: &Card,
        caller: &Caller,
    ) -> anyhow::Result<u64> {
        self.pass(Step::Announce).await;
        self.threads.announce(topic, id, card, caller).await
    }

    async fn close(
        &self,
        topic: &str,
        id: RequestId,
        outcome: &Outcome,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        self.pass(Step::Close).await;
        self.threads.close(topic, id, outcome, by).await
    }
}

/// A fake agent that holds each turn open until `gate` is notified.
fn held(gate: &Arc<Notify>) -> FakeScript {
    FakeScript {
        updates: vec![text_chunk("Je regarde."), text_chunk(" Voilà.")],
        pause: Some((1, gate.clone())),
        ..FakeScript::default()
    }
}

impl Bench {
    async fn held() -> Self {
        let gate = Arc::new(Notify::new());
        let mut bench = bench(held(&gate)).await;
        bench.gate = gate;
        bench
    }

    async fn new_thread(&self) -> ThreadId {
        self.threads
            .create(StartedBy::User, None, "Une autre")
            .await
            .unwrap()
            .id
    }

    async fn assistant(&self, id: ThreadId) -> Arc<Assistant> {
        self.threads.assistant(id).await.unwrap().unwrap()
    }

    fn tokens_of(&self, id: ThreadId) -> Vec<String> {
        self.starts
            .lock()
            .unwrap()
            .iter()
            .filter(|(thread, _)| *thread == id)
            .map(|(_, token)| token.clone())
            .collect()
    }

    /// Sends a message to thread `id` and returns the token its agent got for this turn's
    /// start, once the agent is starting.
    async fn start(&self, id: ThreadId) -> String {
        let before = self.tokens_of(id).len();
        self.assistant(id).await.send("Salut".into()).await;
        timeout(WAIT, async {
            loop {
                if let Some(token) = self.tokens_of(id).get(before) {
                    return token.clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the agent never started")
    }

    async fn client(
        &self,
        token: &str,
        name: &str,
        headers: &[(&'static str, &'static str)],
    ) -> Client {
        let headers: HashMap<HeaderName, HeaderValue> = headers
            .iter()
            .map(|(name, value)| {
                (
                    HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            })
            .collect();
        let transport = StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!("http://{}/mcp", self.addr))
                .auth_header(token)
                .custom_headers(headers),
        );
        let mut info = ClientConfig::default();
        info.client_info = Implementation::new(name, "1.0");
        timeout(WAIT, info.serve(transport)).await.unwrap().unwrap()
    }

    /// The status `/mcp` answers an `initialize` carrying `token`.
    async fn status(&self, token: &str) -> u16 {
        reqwest::Client::new()
            .post(format!("http://{}/mcp", self.addr))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }
}

/// Calls `tool` with `params` (its name filled in) and returns the tool's text, parsed.
async fn call(client: &Client, tool: &str, mut params: Value) -> Value {
    params["name"] = tool.into();
    let params: CallToolRequestParams = serde_json::from_value(params).unwrap();
    let result = timeout(WAIT, client.call_tool(params))
        .await
        .unwrap()
        .unwrap();
    match &result.content[0] {
        rmcp::model::ContentBlock::Text(text) => serde_json::from_str(&text.text).unwrap(),
        other => panic!("{other:?}"),
    }
}

/// Calls `tool` in the background.
fn call_in_background(
    client: &Client,
    tool: &'static str,
    arguments: Value,
) -> tokio::task::JoinHandle<Value> {
    let peer = client.peer().clone();
    tokio::spawn(async move {
        let result = peer
            .call_tool(
                CallToolRequestParams::new(tool)
                    .with_arguments(arguments.as_object().unwrap().clone()),
            )
            .await
            .unwrap();
        match &result.content[0] {
            rmcp::model::ContentBlock::Text(text) => serde_json::from_str(&text.text).unwrap(),
            other => panic!("{other:?}"),
        }
    })
}

/// The next request shown in `assistant`'s stream after the entry `after`: its id and seq.
async fn next_request(assistant: &Assistant, after: u64) -> (u64, u64) {
    timeout(WAIT, async {
        loop {
            let found =
                assistant
                    .log()
                    .since(after)
                    .into_iter()
                    .find_map(|entry| match entry.event {
                        Event::Request { id, .. } => Some((id, entry.seq)),
                        _ => None,
                    });
            if let Some(found) = found {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no request was shown")
}

fn requests_in(assistant: &Assistant) -> usize {
    assistant
        .log()
        .since(0)
        .iter()
        .filter(|entry| matches!(entry.event, Event::Request { .. }))
        .count()
}

#[tokio::test]
async fn thread_identity_comes_from_the_token_only() {
    let bench = Bench::held().await;
    let second = bench.new_thread().await;
    let main_token = bench.start(ThreadId::MAIN).await;
    let token = bench.start(second).await;
    let main_turn = bench.assistant(ThreadId::MAIN).await.current_turn().await;
    let turn = bench.assistant(second).await.current_turn().await;
    assert!(turn.is_some() && main_turn.is_some());

    // Thread 2's agent, everything else in the request naming thread 1.
    let posing = bench
        .client(
            &token,
            "Fronde",
            &[("x-fronde-thread", "1"), ("x-fronde-topic", "conversation")],
        )
        .await;
    let names_thread_one = json!({
        "arguments": {"thread": 1, "thread_id": 1, "topic": "conversation", "caller": "thread:1"},
        "_meta": {"thread": 1, "fronde/thread": "1", "topic": "conversation"},
    });
    let expected = json!({"result": {"caller": "thread:2", "topic": "thread:2", "turn": turn}});
    assert_eq!(
        call(&posing, "test_whoami", names_thread_one.clone()).await,
        expected
    );
    // Through `use_tool` too: the context follows the call.
    let through = json!({
        "arguments": {"name": "test_whoami", "arguments": {"thread": 1}},
        "_meta": {"thread": 1},
    });
    assert_eq!(call(&posing, "use_tool", through).await, expected);

    // Thread 1's agent at the same time: each call is its own thread's.
    let main = bench
        .client(&main_token, "claude-code", &[("x-fronde-thread", "2")])
        .await;
    assert_eq!(
        call(&main, "test_whoami", json!({"arguments": {"thread": 2}})).await,
        json!({"result": {"caller": "thread:1", "topic": "conversation", "turn": main_turn}})
    );
    assert_eq!(
        call(&posing, "test_whoami", names_thread_one).await,
        expected
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn command_line_calls_as_its_thread() {
    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let token = bench.start(thread).await;
    let turn = bench.assistant(thread).await.current_turn().await.unwrap();

    let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
    command
        .args(["run", "test_whoami", "--json-output"])
        .env("FRONDE_URL", format!("http://{}", bench.addr))
        .env("FRONDE_HUB_TOKEN", token)
        .env_remove("FRONDE_LOG")
        .kill_on_drop(true);
    let output = timeout(WAIT, command.output()).await.unwrap().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({"caller": format!("thread:{thread}"), "topic": format!("thread:{thread}"), "turn": turn})
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn outside_token_is_no_thread() {
    let bench = Bench::held().await;
    let second = bench.new_thread().await;
    bench.start(second).await;
    let outside = bench
        .client(TOKEN, "Fronde", &[("x-fronde-thread", "2")])
        .await;
    let params = json!({
        "arguments": {"thread": 2, "topic": "thread:2"},
        "_meta": {"thread": 2},
    });
    assert_eq!(
        call(&outside, "test_whoami", params).await,
        json!({"result": {"caller": "mcp:Fronde", "topic": "conversation", "turn": null}})
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn each_agent_process_gets_its_own_token() {
    let bench = bench(FakeScript::default()).await;
    let second = bench.new_thread().await;
    let main_token = bench.start(ThreadId::MAIN).await;
    let first = bench.start(second).await;
    assert_ne!(main_token, first);
    assert_eq!(first.len(), 64);
    assert_ne!(first, TOKEN);
    for token in [&main_token, &first] {
        assert_eq!(bench.status(token).await, 200);
    }
    // Thread 2's agent stops and starts again: a new token, the old one revoked.
    let assistant = bench.assistant(second).await;
    until_idle(&assistant).await;
    assert!(assistant.stop_agent().await);
    let again = bench.start(second).await;
    assert_ne!(again, first);
    assert_eq!(bench.status(&first).await, 401);
    assert_eq!(bench.status(&again).await, 200);
    // Thread 1's agent never stopped.
    assert_eq!(bench.status(&main_token).await, 200);
    assert_eq!(bench.threads.tokens().len(), 2);
}

/// Waits until `assistant`'s turn is over.
async fn until_idle(assistant: &Assistant) {
    timeout(WAIT, async {
        while assistant.current_turn().await.is_some()
            || !assistant
                .log()
                .since(0)
                .last()
                .is_some_and(|entry| matches!(entry.event, Event::TurnEnded { .. }))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turn never ended");
}

#[tokio::test]
async fn a_stopped_agents_token_is_refused() {
    // Stopped by Fronde while idle.
    let bench = bench(FakeScript::default()).await;
    let second = bench.new_thread().await;
    let token = bench.start(second).await;
    let assistant = bench.assistant(second).await;
    until_idle(&assistant).await;
    assert_eq!(bench.status(&token).await, 200);
    let client = bench.client(&token, "claude-code", &[]).await;
    assert!(assistant.stop_agent().await);
    assert!(!assistant.agent_running());
    assert_eq!(bench.status(&token).await, 401);
    // A session opened before keeps no access either: every request carries the token.
    let refused = timeout(
        WAIT,
        client.call_tool(CallToolRequestParams::new("test_whoami")),
    )
    .await
    .unwrap();
    assert!(refused.is_err(), "{refused:?}");
    assert!(bench.threads.tokens().is_empty());

    // Dropped after a failed turn, which may leave the connection broken.
    let bench = bench_failing().await;
    let second = bench.new_thread().await;
    let token = bench.start(second).await;
    let assistant = bench.assistant(second).await;
    until_idle(&assistant).await;
    assert!(!assistant.agent_running());
    assert_eq!(bench.status(&token).await, 401);
    // Unknown and empty tokens are refused alike.
    assert_eq!(bench.status(&"0".repeat(64)).await, 401);
    assert_eq!(bench.status("").await, 401);
}

async fn bench_failing() -> Bench {
    bench(FakeScript {
        fail_prompt: true,
        ..FakeScript::default()
    })
    .await
}

#[tokio::test]
async fn cards_go_to_the_calling_thread() {
    let bench = Bench::held().await;
    let second = bench.new_thread().await;
    bench.start(ThreadId::MAIN).await;
    let token = bench.start(second).await;
    let main = bench.assistant(ThreadId::MAIN).await;
    let assistant = bench.assistant(second).await;
    let client = bench
        .client(&token, "claude-code", &[("x-fronde-thread", "1")])
        .await;
    let question = json!({"questions": [{
        "question": "Quelle appli installer ?",
        "header": "Appli",
        "options": [
            {"label": "Mealie", "description": "Recettes"},
            {"label": "Seerr", "description": "Films"},
        ],
    }]});
    let asked = call_in_background(&client, "user_ask", question);
    let (id, _) = next_request(&assistant, 0).await;
    assert_eq!(requests_in(&main), 0, "the card went to the main thread");
    let answer = Response::Form {
        values: [(
            "q1".to_owned(),
            ChoiceAnswer {
                selected: vec!["Seerr".into()],
                ..Default::default()
            }
            .into(),
        )]
        .into(),
    };
    bench.requests.answer(id, answer, "alix").await.unwrap();
    let result = timeout(WAIT, asked).await.unwrap().unwrap();
    assert_eq!(result["result"]["status"], "answered", "{result}");
    assert_eq!(result["result"]["answers"][0]["selected"], json!(["Seerr"]));
    // The card closed in thread 2's stream, never in the main one.
    timeout(WAIT, async {
        while !assistant.log().since(0).iter().any(
            |entry| matches!(entry.event, Event::RequestClosed { id: closed, .. } if closed == id),
        ) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(requests_in(&main), 0);
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn ephemeral_secret_stays_in_its_thread() {
    let bench = Bench::held().await;
    let second = bench.new_thread().await;
    let main_token = bench.start(ThreadId::MAIN).await;
    let token = bench.start(second).await;
    let main = bench.client(&main_token, "claude-code", &[]).await;
    let asked = call_in_background(
        &main,
        "user_secret",
        json!({"label": "Mot de passe Nextcloud", "reason": "Pour lire ton agenda."}),
    );
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    let (id, _) = next_request(&main_assistant, 0).await;
    let secret = Response::Secret {
        value: SecretValue::new(CANARY.into()),
        keep: Keep::Conversation,
    };
    bench.requests.answer(id, secret, "alix").await.unwrap();
    let saved = timeout(WAIT, asked).await.unwrap().unwrap();
    let reference = saved["result"]["secret_ref"].as_str().unwrap().to_owned();
    let take = json!({"arguments": {"secret_ref": reference}});

    // Thread 2's agent, even naming thread 1, and an outside client are refused.
    let other = bench
        .client(&token, "Fronde", &[("x-fronde-thread", "1")])
        .await;
    let outside = bench.client(TOKEN, "assistant", &[]).await;
    for client in [&other, &outside] {
        let refused = call(client, "test_take_secret", take.clone()).await;
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|error| error.contains("not for this conversation")),
            "{refused}"
        );
    }
    // Thread 1's agent gets it, once.
    assert_eq!(
        call(&main, "test_take_secret", take.clone()).await,
        json!({"result": {"same": true}})
    );
    assert!(call(&main, "test_take_secret", take).await["error"].is_string());
    bench.gate.notify_waiters();
}

/// The fake agent of the latest start, once it connected.
async fn latest_fake(bench: &Bench, count: usize) -> FakeHandle {
    timeout(WAIT, async {
        loop {
            if let Some(handle) = bench.fakes.lock().unwrap().get(count - 1) {
                return handle.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the fake agent never started")
}

/// An agent process that exits on its own while idle (a crash, say) loses its token: Fronde
/// sees its connection end, and `/mcp` refuses the token.
#[tokio::test]
async fn an_agent_that_exits_on_its_own_loses_its_token() {
    let bench = bench(FakeScript::default()).await;
    let second = bench.new_thread().await;
    let token = bench.start(second).await;
    let assistant = bench.assistant(second).await;
    until_idle(&assistant).await;
    assert!(assistant.agent_running());
    assert_eq!(bench.status(&token).await, 200);

    latest_fake(&bench, 1).await.exit();
    timeout(WAIT, async {
        while assistant.agent_running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("Fronde never saw the agent exit");
    assert_eq!(bench.status(&token).await, 401);
    assert!(bench.threads.tokens().is_empty());
    // The next message starts it again, with a new token.
    let again = bench.start(second).await;
    assert_ne!(again, token);
    assert_eq!(bench.status(&again).await, 200);
}

/// Archiving a thread lets its agent go: its running turn is cancelled, its token refused at
/// once, its process stopped; an idle agent goes the same way.
#[tokio::test]
async fn archiving_a_thread_stops_its_agent_and_revokes_its_token() {
    let bench = Bench::held().await;
    let second = bench.new_thread().await;
    let token = bench.start(second).await;
    let assistant = bench.assistant(second).await;
    let fake = latest_fake(&bench, 1).await;
    assert!(assistant.current_turn().await.is_some());
    assert_eq!(bench.status(&token).await, 200);

    bench.threads.set_archived(second, true).await.unwrap();
    assert_eq!(bench.status(&token).await, 401);
    assert!(!assistant.agent_running());
    bench.gate.notify_waiters();
    until_idle(&assistant).await;
    timeout(WAIT, async {
        while !fake.record().closed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the archived thread's agent never stopped");
    assert!(fake.record().cancels >= 1);
    assert!(bench.threads.tokens().is_empty());

    // An idle agent.
    let bench = bench_idle().await;
    let third = bench.new_thread().await;
    let token = bench.start(third).await;
    let assistant = bench.assistant(third).await;
    until_idle(&assistant).await;
    let fake = latest_fake(&bench, 1).await;
    assert_eq!(bench.status(&token).await, 200);
    bench.threads.set_archived(third, true).await.unwrap();
    assert_eq!(bench.status(&token).await, 401);
    timeout(WAIT, async {
        while !fake.record().closed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the archived thread's idle agent never stopped");
}

async fn bench_idle() -> Bench {
    bench(FakeScript::default()).await
}

/// An MCP session is used only with the token that opened it: another valid token, an agent's
/// or `server.token`, gets 403 in it.
#[tokio::test]
async fn an_mcp_session_keeps_the_token_that_opened_it() {
    let bench = bench(FakeScript::default()).await;
    let second = bench.new_thread().await;
    let agent = bench.start(second).await;
    let assistant = bench.assistant(second).await;
    until_idle(&assistant).await;
    let post = |token: &str, session: Option<&str>, body: &'static str| {
        let mut request = reqwest::Client::new()
            .post(format!("http://{}/mcp", bench.addr))
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .body(body);
        if let Some(session) = session {
            request = request.header("mcp-session-id", session);
        }
        request.send()
    };
    const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
    const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let opened = post(&agent, None, INITIALIZE).await.unwrap();
    assert_eq!(opened.status(), 200);
    let session = opened.headers()["mcp-session-id"]
        .to_str()
        .unwrap()
        .to_owned();
    for other in [TOKEN.to_owned(), bench.start(ThreadId::MAIN).await] {
        let refused = post(&other, Some(&session), INITIALIZED).await.unwrap();
        assert_eq!(refused.status(), 403, "{other}");
    }
    // The token that opened it goes on.
    let went_on = post(&agent, Some(&session), INITIALIZED).await.unwrap();
    assert!(went_on.status().is_success(), "{}", went_on.status());
    // So does another session, opened by the other token.
    let outside = post(TOKEN, None, INITIALIZE).await.unwrap();
    assert_eq!(outside.status(), 200);
}

// Sub-agents: the `threads_*` tools.

const TASK: &str = "Trouve trois recettes de soupe à la courge.";

/// Enough agents at once for a parent, its sub-agents and another thread.
fn many() -> Budget {
    Budget {
        max_running: 8,
        ..Budget::default()
    }
}

/// Every agent, sub-agents included, holds its turns open until the gate is notified.
async fn held_bench() -> Bench {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(held(&gate), None, many()).await;
    bench.gate = gate;
    bench
}

/// The thread's agents hold their turns open; sub-agents play `child`.
async fn held_parent(child: FakeScript) -> Bench {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(held(&gate), Some(child), many()).await;
    bench.gate = gate;
    bench
}

/// Starts a sub-agent of the thread holding `client`'s token: its thread.
async fn start_child(client: &Client, task: &str) -> ThreadId {
    let started = call(
        client,
        "threads_start",
        json!({"arguments": {"task": task}}),
    )
    .await;
    ThreadId(
        started["result"]["thread"]
            .as_i64()
            .unwrap_or_else(|| panic!("{started}")),
    )
}

/// The hub token of thread `id`'s agent, once it started.
async fn token_of(bench: &Bench, id: ThreadId) -> String {
    timeout(WAIT, async {
        loop {
            if let Some(token) = bench.tokens_of(id).last() {
                return token.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent never started")
}

/// What `client` gets from reading, sending to and stopping thread `target`.
async fn refusals(client: &Client, target: i64) -> Vec<Value> {
    let mut answers = Vec::new();
    for (tool, arguments) in [
        ("threads_read", json!({"thread": target})),
        (
            "threads_send",
            json!({"thread": target, "text": "Arrête tout."}),
        ),
        (
            "threads_send",
            json!({"thread": target, "text": "Et alors ?", "wait": true}),
        ),
        ("threads_cancel", json!({"thread": target})),
    ] {
        answers.push(call(client, tool, json!({"arguments": arguments})).await);
    }
    answers
}

fn no_such_thread() -> Value {
    json!({"error": fronde_hub::threads::NO_SUCH_THREAD})
}

async fn tool_names(client: &Client) -> Vec<String> {
    timeout(WAIT, client.list_all_tools())
        .await
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect()
}

/// The sub-agents of `parent`, oldest first.
async fn children_of(bench: &Bench, parent: ThreadId) -> Vec<ThreadId> {
    bench
        .threads
        .list(true)
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.parent == Some(parent))
        .map(|row| row.id)
        .collect()
}

#[tokio::test]
async fn child_cannot_read_parent_thread() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let first = start_child(&main, TASK).await;
    let second = start_child(&main, "Trouve un vin pour la soupe.").await;
    let child = bench
        .client(&token_of(&bench, first).await, "claude-code", &[])
        .await;

    // Its parent, its sibling and an unknown thread get the same answer.
    let unknown = refusals(&child, 999).await;
    assert!(
        unknown.iter().all(|answer| *answer == no_such_thread()),
        "{unknown:?}"
    );
    assert_eq!(refusals(&child, ThreadId::MAIN.0).await, unknown);
    assert_eq!(refusals(&child, second.0).await, unknown);
    // Nothing reached the main thread or the sibling: the main thread's turn goes on.
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    assert!(main_assistant.current_turn().await.is_some());
    assert_eq!(
        main_assistant.status(),
        fronde_protocol::ThreadStatus::Running
    );
    assert_eq!(
        main_assistant
            .log()
            .since(0)
            .iter()
            .filter(|entry| matches!(entry.event, Event::User { .. }))
            .count(),
        1
    );
    assert!(
        !bench
            .assistant(second)
            .await
            .log()
            .since(0)
            .iter()
            .any(|entry| matches!(&entry.event, Event::User { text, .. } if text != "Trouve un vin pour la soupe."))
    );

    // The parent reads its child.
    let read = call(
        &main,
        "threads_read",
        json!({"arguments": {"thread": first.0}}),
    )
    .await;
    assert_eq!(
        read["result"]["items"][0],
        json!({"seq": 1, "kind": "user", "text": TASK}),
        "{read}"
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn a_thread_cannot_drive_another_threads_children() {
    let bench = held_bench().await;
    let other = bench.new_thread().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let other_token = bench.start(other).await;
    // Another thread, everything but its token naming the main thread.
    let posing = bench
        .client(
            &other_token,
            "Fronde",
            &[("x-fronde-thread", "1"), ("x-fronde-topic", "conversation")],
        )
        .await;
    assert_eq!(
        refusals(&posing, child.0).await,
        refusals(&posing, 999).await
    );
    assert!(
        refusals(&posing, child.0)
            .await
            .iter()
            .all(|answer| *answer == no_such_thread())
    );
    let listed = call(
        &posing,
        "threads_list",
        json!({"arguments": {"thread": 1}, "_meta": {"thread": 1}}),
    )
    .await;
    assert_eq!(listed["result"]["children"], json!([]), "{listed}");
    // The main thread's child goes on, untouched.
    assert_eq!(
        bench.assistant(child).await.status(),
        fronde_protocol::ThreadStatus::Running
    );
    bench.gate.notify_waiters();
}

/// The parent of a sub-agent is the thread whose token started it, whatever the call names.
#[tokio::test]
async fn threads_tools_take_the_caller_from_the_token_only() {
    let bench = held_bench().await;
    let other = bench.new_thread().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let posing = bench
        .client(
            &bench.start(other).await,
            "Fronde",
            &[("x-fronde-thread", "1")],
        )
        .await;
    let started = call(
        &posing,
        "threads_start",
        json!({
            "arguments": {
                "task": "Résume la journée.",
                "thread": 1, "parent": 1, "parent_id": 1, "caller": "thread:1", "depth": 0,
            },
            "_meta": {"thread": 1, "fronde/thread": "1"},
        }),
    )
    .await;
    let id = ThreadId(started["result"]["thread"].as_i64().unwrap());
    let row = bench.threads.get(id).await.unwrap().unwrap();
    assert_eq!(row.parent, Some(other));
    assert_eq!(row.started_by, StartedBy::Thread(other));
    assert_eq!(row.depth, 1);
    // Through use_tool too.
    let through = call(
        &posing,
        "use_tool",
        json!({"arguments": {"name": "threads_start", "arguments": {"task": "Autre chose.", "parent": 1}}}),
    )
    .await;
    let through = ThreadId(through["result"]["thread"].as_i64().unwrap());
    assert_eq!(
        bench.threads.get(through).await.unwrap().unwrap().parent,
        Some(other)
    );
    // The main thread sees neither.
    let listed = call(&main, "threads_list", json!({})).await;
    assert_eq!(listed["result"]["children"], json!([]), "{listed}");
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn child_starts_with_only_its_task() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    token_of(&bench, child).await;
    let fake = latest_fake(&bench, 2).await;
    timeout(WAIT, async {
        while fake.record().prompts.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent got no prompt");
    let record = fake.record();
    assert_eq!(record.new_sessions.len(), 1);
    assert!(record.resumes.is_empty(), "a new session, never a resume");
    assert_eq!(
        record.new_sessions[0].cwd,
        thread_dirs(&bench.data, child).work
    );
    assert_eq!(record.prompts, [TASK]);
    let system = serde_json::to_string(&record.new_sessions[0].system_prompt).unwrap();
    assert!(system.contains("You are a sub-agent of Fronde"), "{system}");
    assert!(!system.contains("personal assistant"), "{system}");

    let row = bench.threads.get(child).await.unwrap().unwrap();
    assert_eq!(row.parent, Some(ThreadId::MAIN));
    assert_eq!(row.depth, 1);
    assert_eq!(row.started_by, StartedBy::Thread(ThreadId::MAIN));
    let first = bench.assistant(child).await.log().since(0)[0].event.clone();
    assert_eq!(
        first,
        Event::User {
            text: TASK.into(),
            by: Some("Fronde".into()),
            attachments: Vec::new(),
        }
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn wait_returns_the_final_answer() {
    let bench = held_parent(FakeScript {
        updates: vec![text_chunk("Trois "), text_chunk("recettes.")],
        ..FakeScript::default()
    })
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let waited = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "wait": true}}),
    )
    .await;
    let child = waited["result"]["thread"].as_i64().unwrap();
    assert_eq!(
        waited["result"],
        json!({
            "thread": child,
            "status": "done",
            "outcome": "done",
            "answer": "Trois recettes.",
            "note": fronde_hub::threads::NOTE,
        }),
        "{waited}"
    );
    assert!(
        waited["next"].as_str().unwrap().contains("data"),
        "{waited}"
    );
    assert_eq!(bench.threads.delivered(ThreadId(child)), Some(1));

    // A new turn, waited for too.
    let again = call(
        &main,
        "threads_send",
        json!({"arguments": {"thread": child, "text": "Et une quatrième ?", "wait": true}}),
    )
    .await;
    assert_eq!(again["result"]["status"], "done", "{again}");
    assert_eq!(again["result"]["answer"], "Trois recettes.");
    let entries = bench.assistant(ThreadId(child)).await.log().since(0);
    let second = entries
        .iter()
        .rfind(|entry| matches!(entry.event, Event::User { .. }))
        .unwrap();
    assert_eq!(bench.threads.delivered(ThreadId(child)), Some(second.seq));
    assert_eq!(
        second.event,
        Event::User {
            text: "Et une quatrième ?".into(),
            by: Some("Fronde".into()),
            attachments: Vec::new(),
        }
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn wait_ends_when_the_child_asks() {
    let bench = held_parent(FakeScript {
        ask_permission: true,
        ..FakeScript::default()
    })
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let waited = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "wait": true}}),
    )
    .await;
    assert_eq!(waited["result"]["status"], "waiting_for_user", "{waited}");
    let child = ThreadId(waited["result"]["thread"].as_i64().unwrap());
    let assistant = bench.assistant(child).await;
    assert_eq!(
        requests_in(&assistant),
        1,
        "the card is in the sub-agent's thread"
    );
    assert_eq!(requests_in(&*bench.assistant(ThreadId::MAIN).await), 0);
    assert_eq!(bench.threads.delivered(child), None);
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn wait_timeout_leaves_the_child_running() {
    let child_gate = Arc::new(Notify::new());
    let bench = held_parent(held(&child_gate)).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let waited = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "wait": true, "timeout_secs": 1}}),
    )
    .await;
    assert_eq!(waited["result"]["status"], "running", "{waited}");
    let child = ThreadId(waited["result"]["thread"].as_i64().unwrap());
    let assistant = bench.assistant(child).await;
    assert_eq!(assistant.status(), fronde_protocol::ThreadStatus::Running);
    assert!(assistant.current_turn().await.is_some());
    // It ends on its own, with its answer, read in the parent's next turn.
    let before = turn_of(&bench, ThreadId::MAIN).await;
    child_gate.notify_one();
    until_idle(&assistant).await;
    // Release the parent's first turn so next_turn can proceed before until_woken runs.
    bench.gate.notify_one();
    next_turn(&bench, ThreadId::MAIN, before).await;
    let read = call(
        &main,
        "threads_read",
        json!({"arguments": {"thread": child.0}}),
    )
    .await;
    let items = read["result"]["items"].as_array().unwrap();
    assert_eq!(
        items[1],
        json!({"seq": 2, "kind": "assistant", "text": "Je regarde. Voilà."})
    );
    assert_eq!(
        items[2],
        json!({"seq": 4, "kind": "turn_ended", "outcome": "done"})
    );
    assert_eq!(read["result"]["status"], "done");
    // Nobody waited any more: its result woke the parent.
    until_woken(&bench, ThreadId::MAIN, child).await;
    bench.gate.notify_waiters();
}

/// Waits until thread `parent` was woken by a result of its sub-agent `child`: a
/// `ChildEnded` entry of it, then that entry's `Woken`. Lets the held turns go meanwhile.
async fn until_woken(bench: &Bench, parent: ThreadId, child: ThreadId) {
    let assistant = bench.assistant(parent).await;
    timeout(WAIT, async {
        loop {
            bench.gate.notify_waiters();
            let entries = assistant.log().since(0);
            let woke = entries.iter().any(|ended| {
                matches!(ended.event, Event::ChildEnded { thread, .. } if thread == child)
                    && entries.iter().any(|woken| {
                        matches!(woken.event, Event::Woken { child_ended } if child_ended == ended.seq)
                    })
            });
            if woke {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("thread {parent} was never woken by {child}: {:?}", events_of(&assistant)));
}

#[tokio::test]
async fn cancelled_call_stops_waiting_not_the_child() {
    let child_gate = Arc::new(Notify::new());
    let bench = held_parent(held(&child_gate)).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let mut call = Box::pin(
        main.peer().call_tool_once(
            CallToolRequestParams::new("threads_start").with_arguments(
                json!({"task": TASK, "wait": true})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
        ),
    );
    let child = tokio::select! {
        ended = &mut call => panic!("the call ended before it started waiting: {ended:?}"),
        waiting = timeout(WAIT, async {
            loop {
                if let Some(&child) = children_of(&bench, ThreadId::MAIN).await.first()
                    && bench.threads.waiting(child) > 0
                {
                    return child;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }) => waiting.expect("the call never started waiting"),
    };

    // Dropping the call sends `notifications/cancelled`.
    drop(call);
    timeout(WAIT, async {
        while bench.threads.waiting(child) > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the call did not stop waiting");

    let assistant = bench.assistant(child).await;
    assert_eq!(assistant.status(), fronde_protocol::ThreadStatus::Running);
    child_gate.notify_one();
    until_idle(&assistant).await;
    assert_eq!(
        assistant.status(),
        fronde_protocol::ThreadStatus::Done,
        "the sub-agent finished its turn"
    );
    assert_eq!(
        bench.threads.delivered(child),
        None,
        "nobody was waiting any more to take its result"
    );
}

#[tokio::test]
async fn retry_with_the_same_client_request_id_joins_the_child() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let args = json!({"arguments": {"task": TASK, "client_request_id": "soupe-1"}});
    let first = call(&main, "threads_start", args.clone()).await;
    let again = call(&main, "threads_start", args.clone()).await;
    let child = first["result"]["thread"].clone();
    assert_eq!(again["result"]["thread"], child, "{again}");
    assert_eq!(again["result"]["joined"], true);
    assert!(first["result"].get("joined").is_none());
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    // The same id for another task, or another title, is refused.
    for other in [
        json!({"task": "Autre chose.", "client_request_id": "soupe-1"}),
        json!({"task": TASK, "title": "Soupes", "client_request_id": "soupe-1"}),
    ] {
        let refused = call(&main, "threads_start", json!({"arguments": other})).await;
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|error| error.contains("already started sub-agent")),
            "{refused}"
        );
    }
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);

    // Another turn of the parent (the child's wake, or a new message): the same call does not
    // join the earlier child.
    let before = turn_of(&bench, ThreadId::MAIN).await;
    bench.gate.notify_waiters();
    next_turn(&bench, ThreadId::MAIN, before).await;
    let refused = call(&main, "threads_start", args).await;
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("another turn")),
        "{refused}"
    );
    let fresh = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "client_request_id": "soupe-2"}}),
    )
    .await;
    assert_ne!(fresh["result"]["thread"], child, "{fresh}");
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 2);
    // Nobody waited for the first one: its result woke the parent.
    until_woken(&bench, ThreadId::MAIN, ThreadId(child.as_i64().unwrap())).await;
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn threads_start_is_hidden_and_refused_past_max_depth() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let all = [
        "threads_cancel",
        "threads_list",
        "threads_read",
        "threads_send",
        "threads_start",
    ];
    let names = tool_names(&main).await;
    for name in all {
        assert!(
            names.contains(&name.to_owned()),
            "{name} missing from {names:?}"
        );
    }
    let child = start_child(&main, TASK).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let names = tool_names(&child_client).await;
    for name in ["threads_start", "threads_send"] {
        assert!(
            !names.contains(&name.to_owned()),
            "{name} offered to a sub-agent"
        );
    }
    for name in ["threads_read", "threads_list", "threads_cancel"] {
        assert!(
            names.contains(&name.to_owned()),
            "{name} missing from {names:?}"
        );
    }
    // Refused when called anyway, directly or through use_tool: no grandchild.
    let direct = call(
        &child_client,
        "threads_start",
        json!({"arguments": {"task": TASK}}),
    )
    .await;
    let through = call(
        &child_client,
        "use_tool",
        json!({"arguments": {"name": "threads_start", "arguments": {"task": TASK}}}),
    )
    .await;
    let too_deep = fronde_agent::threads::Delegation::TooDeep { max_depth: 1 }.to_string();
    for refused in [&direct, &through] {
        assert_eq!(*refused, json!({"error": too_deep}), "{refused}");
    }
    // The instructions speak of delegating to the thread that may, not to its sub-agent.
    let says = |client: &Client| {
        client
            .peer_info()
            .and_then(|info| info.instructions.clone())
            .unwrap_or_default()
            .contains("threads_start a sub-agent")
    };
    assert!(says(&main));
    assert!(!says(&child_client));
    // The threads refuse it too, whoever asks.
    let error = bench
        .threads
        .start_child(
            child,
            None,
            fronde_agent::threads::ChildTask {
                task: TASK.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<fronde_agent::threads::Delegation>(),
        Some(&fronde_agent::threads::Delegation::TooDeep { max_depth: 1 })
    );
    assert!(children_of(&bench, child).await.is_empty());
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn outside_client_gets_no_threads_tools() {
    let bench = held_bench().await;
    bench.start(ThreadId::MAIN).await;
    let outside = bench
        .client(TOKEN, "Fronde", &[("x-fronde-thread", "1")])
        .await;
    let names = tool_names(&outside).await;
    assert!(
        !names.iter().any(|name| name.starts_with("threads_")),
        "{names:?}"
    );
    for (tool, arguments) in [
        ("threads_start", json!({"task": TASK, "thread": 1})),
        ("threads_list", json!({})),
        ("threads_read", json!({"thread": 1})),
    ] {
        let refused = call(
            &outside,
            tool,
            json!({"arguments": arguments, "_meta": {"thread": 1}}),
        )
        .await;
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|error| error.contains("outside MCP client")),
            "{tool}: {refused}"
        );
    }
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn threads_list_shows_children_and_models() {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(
        FakeScript {
            models: true,
            ..held(&gate)
        },
        Some(FakeScript {
            models: true,
            ..FakeScript::default()
        }),
        many(),
    )
    .await;
    bench.gate = gate;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    timeout(WAIT, async {
        while bench.threads.models("claude").await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the models were never learnt");

    // A model the provider does not offer, an unknown provider and ones without an
    // account are refused, saying what may be chosen.
    for (arguments, expected) in [
        (
            json!({"task": TASK, "model": "gpt-9"}),
            "fake-small, fake-large",
        ),
        (
            json!({"task": TASK, "provider": "mistral"}),
            "use claude, codex or opencode",
        ),
        (
            json!({"task": TASK, "provider": "gemini"}),
            "unknown provider",
        ),
        (
            json!({"task": TASK, "provider": "codex"}),
            "choose one of: claude",
        ),
        (
            json!({"task": TASK, "provider": "claude", "model": "fake-huge"}),
            "fake-small, fake-large",
        ),
    ] {
        let refused = call(&main, "threads_start", json!({"arguments": arguments})).await;
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|error| error.contains(expected)),
            "{refused}"
        );
    }
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());

    let started = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "provider": "claude", "model": "fake-large", "title": "Soupes"}}),
    )
    .await;
    let child = ThreadId(started["result"]["thread"].as_i64().unwrap());
    token_of(&bench, child).await;
    let fake = latest_fake(&bench, 2).await;
    timeout(WAIT, async {
        while !fake
            .record()
            .config_sets
            .contains(&("model".to_owned(), "fake-large".to_owned()))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent's model was never set");

    let listed = call(&main, "threads_list", json!({})).await;
    let children = listed["result"]["children"].as_array().unwrap();
    assert_eq!(children.len(), 1, "{listed}");
    assert_eq!(children[0]["thread"], child.0);
    assert_eq!(children[0]["title"], "Soupes");
    assert_eq!(children[0]["provider"], "claude");
    assert_eq!(children[0]["model"], "fake-large");
    assert!(children[0]["status"].is_string());
    assert_eq!(
        listed["result"]["providers"],
        json!([{"id": "claude", "background": "unknown", "account": "claude", "models": [
            {"id": "fake-small", "name": "fake small"},
            {"id": "fake-large", "name": "fake large"},
            {"id": "fake-review", "name": "fake review"},
        ]}])
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn cancel_stops_the_child_and_keeps_what_it_wrote() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let assistant = bench.assistant(child).await;
    timeout(WAIT, async {
        while !assistant
            .log()
            .since(0)
            .iter()
            .any(|entry| matches!(entry.event, Event::Assistant { .. }))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let stopped = call(
        &main,
        "threads_cancel",
        json!({"arguments": {"thread": child.0, "reason": "Plus besoin."}}),
    )
    .await;
    assert_eq!(
        stopped["result"],
        json!({"thread": child.0, "stopped": true}),
        "{stopped}"
    );
    // The sub-agent was told to stop; its parent's own turn goes on.
    let fake = latest_fake(&bench, 2).await;
    assert!(fake.record().cancels >= 1);
    assert!(
        bench
            .assistant(ThreadId::MAIN)
            .await
            .current_turn()
            .await
            .is_some()
    );
    // The fake agent ends its turn once released; the parent reads it in its next turn.
    let before = turn_of(&bench, ThreadId::MAIN).await;
    bench.gate.notify_waiters();
    until_idle(&assistant).await;
    next_turn(&bench, ThreadId::MAIN, before).await;
    let read = call(
        &main,
        "threads_read",
        json!({"arguments": {"thread": child.0}}),
    )
    .await;
    let items = read["result"]["items"].as_array().unwrap();
    assert!(
        items.iter().any(|item| item["kind"] == "notice"
            && item["text"].as_str().unwrap().contains("Plus besoin.")),
        "{read}"
    );
    assert!(
        items.iter().any(|item| item["kind"] == "assistant"),
        "{read}"
    );
    // The parent asked for it: the stopped turn woke nobody.
    assert_eq!(
        children_ended_in(&*bench.assistant(ThreadId::MAIN).await),
        []
    );
    // Stopping it again stops nothing; its result stays.
    let again = call(
        &main,
        "threads_cancel",
        json!({"arguments": {"thread": child.0}}),
    )
    .await;
    assert_eq!(again["result"]["stopped"], false, "{again}");
    bench.gate.notify_waiters();
}

/// Thread `id`'s running turn, before its agent is released: see [`next_turn`].
async fn turn_of(bench: &Bench, id: ThreadId) -> Option<u64> {
    bench.assistant(id).await.current_turn().await
}

/// Waits for thread `id`'s next turn after `before`, once its agent is released, with the same
/// agent and token: the wake of a sub-agent whose result no call waited for, or else a new
/// message, sent once the thread is idle.
async fn next_turn(bench: &Bench, id: ThreadId, before: Option<u64>) {
    let assistant = bench.assistant(id).await;
    timeout(WAIT, async {
        loop {
            match assistant.current_turn().await {
                Some(turn) if Some(turn) != before => return,
                None if !matches!(
                    assistant.status(),
                    fronde_protocol::ThreadStatus::Running | fronde_protocol::ThreadStatus::Queued
                ) =>
                {
                    assistant.send("Encore".into()).await;
                }
                _ => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
    })
    .await
    .expect("no next turn");
}

#[tokio::test]
async fn children_running_at_once_are_capped() {
    use fronde_agent::threads::Delegation;
    let bench = held_bench().await;
    // The documented default, read from the threads as configured.
    let max_children_running = bench.threads.limits().children_running;
    assert_eq!(max_children_running, 3);
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let mut children = Vec::new();
    for n in 0..max_children_running {
        children.push(start_child(&main, &format!("Tâche {n}.")).await);
    }
    for child in &children {
        let assistant = bench.assistant(*child).await;
        assert!(matches!(
            assistant.status(),
            fronde_protocol::ThreadStatus::Running | fronde_protocol::ThreadStatus::Queued
        ));
    }
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    let limit = Delegation::TooManyRunning {
        limit: max_children_running,
    }
    .to_string();
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    assert!(limit.contains("3 sub-agents running"), "{limit}");
    assert!(limit.contains("[threads] children_running"), "{limit}");
    assert_eq!(
        children_of(&bench, ThreadId::MAIN).await.len(),
        max_children_running
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn children_kept_are_capped() {
    use fronde_agent::threads::Delegation;
    // The documented default is 200: a guard against clutter. A smaller one, configured, is
    // enforced the same way.
    assert_eq!(Limits::default().children_kept, 200);
    let max_children_kept = 30;
    let bench = limited(
        None,
        Limits {
            children_kept: max_children_kept,
            // Every child created here counts in the day's too.
            children_per_day: 100,
            ..Limits::default()
        },
    )
    .await;
    assert_eq!(bench.threads.limits().children_kept, max_children_kept);
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let mut kept = Vec::new();
    for n in 0..max_children_kept {
        let row = bench
            .threads
            .create(
                StartedBy::Thread(ThreadId::MAIN),
                Some(ThreadId::MAIN),
                &format!("Ancienne {n}"),
            )
            .await
            .unwrap();
        kept.push(row.id);
    }
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    let limit = Delegation::TooManyKept {
        limit: max_children_kept,
    }
    .to_string();
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    assert!(limit.contains("30 sub-agents"), "{limit}");
    assert!(limit.contains("[threads] children_kept"), "{limit}");
    assert_eq!(
        children_of(&bench, ThreadId::MAIN).await.len(),
        max_children_kept
    );
    // An archived one no longer counts.
    bench.threads.set_archived(kept[0], true).await.unwrap();
    start_child(&main, "Une de plus.").await;
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn an_archived_thread_cannot_delegate() {
    let bench = held_bench().await;
    let other = bench.new_thread().await;
    bench.threads.set_archived(other, true).await.unwrap();
    let error = bench
        .threads
        .start_child(
            other,
            Some(1),
            fronde_agent::threads::ChildTask {
                task: TASK.into(),
                ..Default::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<fronde_agent::threads::Delegation>(),
        Some(&fronde_agent::threads::Delegation::CallerArchived)
    );
    assert!(children_of(&bench, other).await.is_empty());
}

/// A thread's token outlives its turns while its agent idles, and a process the agent started
/// holds it too: the tools that act refuse it outside a turn.
#[tokio::test]
async fn threads_tools_refuse_a_thread_out_of_its_turn() {
    let bench = bench_with(FakeScript::default(), None, many()).await;
    let token = bench.start(ThreadId::MAIN).await;
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    until_idle(&main_assistant).await;
    assert_eq!(
        bench.status(&token).await,
        200,
        "the idle agent's token lives"
    );
    let main = bench.client(&token, "claude-code", &[]).await;
    let out_of_turn = json!({"error": fronde_hub::threads::OUT_OF_TURN});
    for (tool, arguments) in [
        ("threads_start", json!({"task": TASK})),
        ("threads_start", json!({"task": TASK, "wait": true})),
        ("threads_send", json!({"thread": 2, "text": "Salut"})),
        ("threads_read", json!({"thread": 2})),
        ("threads_cancel", json!({"thread": 2})),
    ] {
        let refused = call(&main, tool, json!({"arguments": arguments})).await;
        assert_eq!(refused, out_of_turn, "{tool}");
    }
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());
    // Listing tells nothing it could act on.
    let listed = call(&main, "threads_list", json!({})).await;
    assert_eq!(listed["result"]["children"], json!([]), "{listed}");
}

#[tokio::test]
async fn a_thread_cannot_reach_itself() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let itself = json!({"error": fronde_agent::threads::Delegation::Itself.to_string()});
    for (client, id) in [(&main, ThreadId::MAIN), (&child_client, child)] {
        let assistant = bench.assistant(id).await;
        let messages = |assistant: &Assistant| {
            assistant
                .log()
                .since(0)
                .iter()
                .filter(|entry| matches!(entry.event, Event::User { .. }))
                .count()
        };
        let before = messages(&assistant);
        let turn = assistant.current_turn().await;
        assert!(turn.is_some());
        for answer in refusals(client, id.0).await {
            assert_eq!(answer, itself, "thread {id}");
        }
        assert_eq!(messages(&assistant), before, "thread {id}");
        assert_eq!(
            assistant.current_turn().await,
            turn,
            "thread {id} was stopped"
        );
    }
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn the_same_client_request_id_from_another_parent_starts_its_own_child() {
    let bench = held_bench().await;
    let other = bench.new_thread().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let other_client = bench
        .client(&bench.start(other).await, "claude-code", &[])
        .await;
    let args = json!({"arguments": {"task": TASK, "client_request_id": "soupe-1"}});
    let first = call(&main, "threads_start", args.clone()).await;
    let second = call(&other_client, "threads_start", args).await;
    assert!(second["result"].get("joined").is_none(), "{second}");
    assert_ne!(first["result"]["thread"], second["result"]["thread"]);
    let id = ThreadId(second["result"]["thread"].as_i64().unwrap());
    assert_eq!(
        bench.threads.get(id).await.unwrap().unwrap().parent,
        Some(other)
    );
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    assert_eq!(children_of(&bench, other).await, [id]);
    bench.gate.notify_waiters();
}

/// A wait ends with the turn of the thread that waits: nobody would read its answer.
#[tokio::test]
async fn a_wait_ends_with_the_callers_turn() {
    let child_gate = Arc::new(Notify::new());
    let bench = held_parent(FakeScript {
        updates: vec![text_chunk("Je cherche."), text_chunk(" Trouvé.")],
        pause: Some((1, child_gate.clone())),
        ..FakeScript::default()
    })
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let waiting = call_in_background(&main, "threads_start", json!({"task": TASK, "wait": true}));
    let child = timeout(WAIT, async {
        loop {
            if let Some(child) = children_of(&bench, ThreadId::MAIN).await.first() {
                let assistant = bench.assistant(*child).await;
                if assistant
                    .log()
                    .since(0)
                    .iter()
                    .any(|entry| matches!(entry.event, Event::Assistant { .. }))
                {
                    return *child;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent never started");
    // The parent's turn ends; its wait ends with it, long before its timeout.
    bench.gate.notify_waiters();
    let waited = timeout(WAIT, waiting).await.unwrap().unwrap();
    assert_eq!(waited["result"]["status"], "running", "{waited}");
    let assistant = bench.assistant(child).await;
    assert_eq!(assistant.status(), fronde_protocol::ThreadStatus::Running);
    child_gate.notify_waiters();
    until_idle(&assistant).await;
    assert_eq!(
        bench.threads.delivered(child),
        None,
        "nobody took its result"
    );
}

/// A sub-agent waiting for an agent slot: the wait says so at once.
#[tokio::test]
async fn a_wait_says_when_the_child_waits_for_an_agent() {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(
        held(&gate),
        None,
        Budget {
            max_running: 2,
            ..Budget::default()
        },
    )
    .await;
    bench.gate = gate;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    // The one slot left besides the main thread's goes to the first sub-agent.
    let first = start_child(&main, TASK).await;
    token_of(&bench, first).await;
    let waited = timeout(
        WAIT,
        call(
            &main,
            "threads_start",
            json!({"arguments": {"task": "Une autre.", "wait": true}}),
        ),
    )
    .await
    .expect("the wait ran to its timeout");
    assert_eq!(waited["result"]["status"], "queued", "{waited}");
    let second = ThreadId(waited["result"]["thread"].as_i64().unwrap());
    assert_eq!(
        bench.assistant(second).await.status(),
        fronde_protocol::ThreadStatus::Queued
    );
    bench.gate.notify_waiters();
}

// Limits and cancellation: `[threads]`.

/// [`held_bench`] with `limits`, sub-agents playing `child` when given.
async fn limited(child: Option<FakeScript>, limits: fronde_agent::threads::Limits) -> Bench {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(held(&gate), child, Budget { limits, ..many() }).await;
    bench.gate = gate;
    bench
}

/// A sub-agent that asks a permission in each turn and waits for the answer: its turn ends
/// only when stopped (or answered).
fn asking() -> FakeScript {
    FakeScript {
        updates: vec![text_chunk("Je cherche.")],
        ask_permission: true,
        ..FakeScript::default()
    }
}

fn events_of(assistant: &Assistant) -> Vec<Event> {
    assistant
        .log()
        .since(0)
        .into_iter()
        .map(|entry| entry.event)
        .collect()
}

fn children_ended_in(assistant: &Assistant) -> Vec<(ThreadId, fronde_protocol::TurnOutcome)> {
    events_of(assistant)
        .into_iter()
        .filter_map(|event| match event {
            Event::ChildEnded {
                thread, outcome, ..
            } => Some((thread, outcome)),
            _ => None,
        })
        .collect()
}

fn cancelled() -> Event {
    Event::TurnEnded {
        outcome: fronde_protocol::TurnOutcome::Cancelled,
    }
}

/// The documented defaults are the configuration's, and every `[threads]` value reaches the
/// threads.
#[test]
fn the_limits_come_from_threads_config() {
    use fronde_agent::threads::Limits;
    let config = |threads: &str| -> fronde_hub::config::Config {
        toml::from_str(&format!(
            "[server]\ntoken = {{ env = \"UNUSED\" }}\n[data]\ndir = \"/nonexistent\"\ntimezone = \"Europe/Paris\"\nuser = \"alix\"\n[memory]\ngit = false\n{threads}"
        ))
        .unwrap()
    };
    let defaults = fronde::budget(&config(""));
    assert_eq!(
        defaults.limits,
        Limits {
            max_depth: 1,
            children_running: 3,
            children_per_day: 30,
            children_kept: 200,
            child_turns_per_day: 100,
            child_turn_timeout: Duration::from_secs(30 * 60),
            wakes_without_owner: 10,
            proposal_review_tool_calls: 8,
            reserve: 30,
            schedule_wait: Duration::from_secs(24 * 60 * 60),
        }
    );
    assert_eq!(
        fronde::children_line(&config("")),
        "your threads may start sub-agents, theirs may not; 3 running at once per thread, 200 \
         kept per thread, 30m per turn, 10 wakes in a row without you; 30% of each subscription \
         window kept for you; 30 a day in all (100 turns), daily counts apply only without a \
         usage reading"
    );
    let set = config(
        "[threads]\nmax_depth = 2\nchildren_running = 5\nchildren_per_day = 50\nchildren_kept = 80\nchild_turns_per_day = 70\nchild_turn_timeout = \"1h\"\nwakes_without_owner = 4\nproposal_review_tool_calls = 3\nreserve = \"15%\"\n",
    );
    assert_eq!(
        fronde::budget(&set).limits,
        Limits {
            max_depth: 2,
            children_running: 5,
            children_per_day: 50,
            children_kept: 80,
            child_turns_per_day: 70,
            child_turn_timeout: Duration::from_secs(3600),
            wakes_without_owner: 4,
            proposal_review_tool_calls: 3,
            reserve: 15,
            schedule_wait: Duration::from_secs(24 * 60 * 60),
        }
    );
    assert!(
        fronde::children_line(&config("[threads]\nreserve = \"0%\"\n"))
            .ends_with("no reserve kept for you (reserve = \"0%\"); 30 a day in all (100 turns)"),
        "reserve off"
    );
    assert!(
        fronde::children_line(&set).starts_with("sub-agents go 2 levels deep"),
        "{}",
        fronde::children_line(&set)
    );
    assert!(
        fronde::children_line(&config("[threads]\nmax_depth = 0\n")).starts_with("off"),
        "max_depth 0"
    );
}

/// `max_depth = 0`: no thread may start sub-agents; the tools are hidden and refused, and the
/// refusal names the setting.
#[tokio::test]
async fn max_depth_zero_turns_sub_agents_off() {
    use fronde_agent::threads::Delegation;
    let bench = limited(
        None,
        Limits {
            max_depth: 0,
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let names = tool_names(&main).await;
    for name in ["threads_start", "threads_send"] {
        assert!(!names.contains(&name.to_owned()), "{name} offered");
    }
    let refused = call(
        &main,
        "use_tool",
        json!({"arguments": {"name": "threads_start", "arguments": {"task": TASK}}}),
    )
    .await;
    let off = Delegation::TooDeep { max_depth: 0 }.to_string();
    assert_eq!(refused, json!({"error": off}), "{refused}");
    assert!(off.contains("[threads] max_depth is 0"), "{off}");
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());
    bench.gate.notify_waiters();
}

/// A configured `children_running` is the cap, named in the refusal.
#[tokio::test]
async fn children_running_limit() {
    use fronde_agent::threads::Delegation;
    let bench = limited(
        None,
        Limits {
            children_running: 1,
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    start_child(&main, TASK).await;
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    let limit = Delegation::TooManyRunning { limit: 1 }.to_string();
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    assert!(limit.contains("[threads] children_running"), "{limit}");
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    bench.gate.notify_waiters();
}

/// `children_per_day` counts the sub-agents every thread started in 24 hours, archived ones
/// included: archiving frees no place in it.
#[tokio::test]
async fn children_per_day_limit() {
    use fronde_agent::threads::Delegation;
    let bench = limited(
        None,
        Limits {
            children_per_day: 3,
            ..Limits::default()
        },
    )
    .await;
    let other = bench.new_thread().await;
    for title in ["Hier", "Avant-hier"] {
        let row = bench
            .threads
            .create(StartedBy::Thread(other), Some(other), title)
            .await
            .unwrap();
        bench.threads.set_archived(row.id, true).await.unwrap();
    }
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    start_child(&main, TASK).await;
    let limit = Delegation::TooManyToday { limit: 3 }.to_string();
    assert!(limit.contains("[threads] children_per_day"), "{limit}");
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    // Another thread is refused too: the count is for all of them.
    let second = bench
        .client(&bench.start(other).await, "claude-code", &[])
        .await;
    let refused = call(
        &second,
        "threads_start",
        json!({"arguments": {"task": "Une autre."}}),
    )
    .await;
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    bench.gate.notify_waiters();
}

/// A sub-agent's turn past `child_turn_timeout` is stopped as Stop does: a notice, its card
/// closed, its end cancelled, and its parent told so in a `ChildEnded` entry. The parent's own
/// turn, longer, is not a sub-agent's and goes on.
#[tokio::test]
async fn child_turn_times_out() {
    use fronde_agent::threads::Limits;
    // Shorter than its card's own timeout (30 minutes), which would end the turn first.
    let bench = limited(
        Some(asking()),
        Limits {
            child_turn_timeout: Duration::from_secs(10 * 60),
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let assistant = bench.assistant(child).await;
    // The turn has its card: only its timeout ends it now, on a clock moved by hand.
    next_request(&assistant, 0).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(10 * 60 + 1)).await;
    tokio::time::resume();
    until_idle(&assistant).await;
    let shown = events_of(&assistant);
    assert!(
        shown.iter().any(|event| matches!(
            event,
            Event::Notice { text } if text.starts_with(fronde_agent::assistant::TIMED_OUT)
                && text.contains("10m")
                && text.contains("[threads] child_turn_timeout")
        )),
        "{shown:?}"
    );
    assert_eq!(shown.last(), Some(&cancelled()), "{shown:?}");
    assert!(
        !bench
            .requests
            .pending_by_topic()
            .await
            .unwrap()
            .contains_key(&format!("thread:{child}")),
        "its card is closed"
    );
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    assert_eq!(
        children_ended_in(&main_assistant),
        [(child, fronde_protocol::TurnOutcome::Cancelled)]
    );
    assert!(main_assistant.current_turn().await.is_some());
    bench.gate.notify_waiters();
}

/// `threads_cancel` stops the whole tree under the sub-agent named, deepest first, with their
/// cards; none of the turns stopped wakes a parent. With `max_depth = 2` a sub-agent may start
/// its own, which may not.
#[tokio::test]
async fn cancel_reaches_grandchildren() {
    use fronde_agent::threads::Delegation;
    let bench = limited(
        Some(asking()),
        Limits {
            max_depth: 2,
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let child_assistant = bench.assistant(child).await;
    next_request(&child_assistant, 0).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let grandchild = start_child(&child_client, "Une partie de la tâche.").await;
    let grandchild_assistant = bench.assistant(grandchild).await;
    next_request(&grandchild_assistant, 0).await;
    // Two levels under the owner's thread, and no more.
    let grandchild_client = bench
        .client(&token_of(&bench, grandchild).await, "claude-code", &[])
        .await;
    let refused = call(
        &grandchild_client,
        "threads_start",
        json!({"arguments": {"task": "Encore plus bas."}}),
    )
    .await;
    let too_deep = Delegation::TooDeep { max_depth: 2 }.to_string();
    assert_eq!(refused, json!({"error": too_deep}), "{refused}");
    assert!(too_deep.contains("[threads] max_depth"), "{too_deep}");

    let stopped = call(
        &main,
        "threads_cancel",
        json!({"arguments": {"thread": child.0}}),
    )
    .await;
    assert_eq!(stopped["result"]["stopped"], true, "{stopped}");
    for assistant in [&child_assistant, &grandchild_assistant] {
        until_idle(assistant).await;
        let shown = events_of(assistant);
        assert_eq!(shown.last(), Some(&cancelled()), "{shown:?}");
    }
    let pending = bench.requests.pending_by_topic().await.unwrap();
    for id in [child, grandchild] {
        assert!(
            !pending.contains_key(&format!("thread:{id}")),
            "{pending:?}"
        );
    }
    // Nobody is woken: the one who stopped them knows.
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    assert_eq!(children_ended_in(&child_assistant), []);
    assert_eq!(children_ended_in(&main_assistant), []);
    assert!(main_assistant.current_turn().await.is_some());
    bench.gate.notify_waiters();
}

/// Archiving a thread stops its sub-agents' turns, which stay, not archived, and wake nobody;
/// the secrets given in its cards for the conversation are forgotten, another thread's kept.
#[tokio::test]
async fn archive_cancels_children_and_forgets_secrets() {
    let bench = limited(Some(asking()), fronde_agent::threads::Limits::default()).await;
    let parent = bench.new_thread().await;
    let parent_client = bench
        .client(&bench.start(parent).await, "claude-code", &[])
        .await;
    let child = start_child(&parent_client, TASK).await;
    let child_assistant = bench.assistant(child).await;
    next_request(&child_assistant, 0).await;
    let secrets = bench.requests.secrets().unwrap().store().clone();
    let put = async |topic: &str| {
        let scope = EphemeralScope {
            topic: topic.into(),
            asker: "claude-code".into(),
        };
        let kept = secrets
            .put(
                scope.clone(),
                None,
                SecretString::from(CANARY),
                Lifetime::For(Duration::from_secs(60 * 60)),
            )
            .await
            .unwrap();
        let Kept::Memory { reference, .. } = kept else {
            panic!("held in memory");
        };
        (reference, scope)
    };
    let (parents, parent_scope) = put(&format!("thread:{parent}")).await;
    let (childs, child_scope) = put(&format!("thread:{child}")).await;
    let (mains, main_scope) = put("conversation").await;

    bench.threads.set_archived(parent, true).await.unwrap();
    until_idle(&child_assistant).await;
    assert_eq!(events_of(&child_assistant).last(), Some(&cancelled()));
    let child_row = bench.threads.get(child).await.unwrap().unwrap();
    assert!(child_row.archived_at.is_none(), "the sub-agent stays");
    assert_eq!(children_ended_in(&*bench.assistant(parent).await), []);
    assert!(
        secrets.take(parents.as_str(), &parent_scope).is_err(),
        "the archived thread's secret is forgotten"
    );
    assert!(
        secrets.take(childs.as_str(), &child_scope).is_err(),
        "and its sub-agent's"
    );
    assert!(secrets.take(mains.as_str(), &main_scope).is_ok());

    // A sub-agent archived on its own wakes its parent no more.
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let second = start_child(&main, "Une autre tâche.").await;
    let second_assistant = bench.assistant(second).await;
    next_request(&second_assistant, 0).await;
    bench.threads.set_archived(second, true).await.unwrap();
    until_idle(&second_assistant).await;
    assert_eq!(events_of(&second_assistant).last(), Some(&cancelled()));
    // Its parent is told it was archived, by an entry that wakes nothing: its stopped turn's
    // result never comes.
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    assert_eq!(
        children_ended_in(&main_assistant),
        [(second, fronde_protocol::TurnOutcome::Archived)]
    );
    assert!(
        !events_of(&main_assistant)
            .iter()
            .any(|event| matches!(event, Event::Woken { .. })),
        "not woken"
    );
    bench.gate.notify_waiters();
}

/// Stop on a parent stops its own turn only: its sub-agent goes on. Stop in a sub-agent's own
/// thread, which its parent did not ask for, ends its turn cancelled and wakes the parent.
#[tokio::test]
async fn stop_on_parent_leaves_children_running() {
    let bench = limited(Some(asking()), fronde_agent::threads::Limits::default()).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let child_assistant = bench.assistant(child).await;
    next_request(&child_assistant, 0).await;
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    main_assistant.cancel().await;
    bench.gate.notify_waiters();
    until_idle(&main_assistant).await;
    assert!(child_assistant.current_turn().await.is_some());
    assert_eq!(
        child_assistant.status(),
        fronde_protocol::ThreadStatus::Running
    );

    child_assistant.cancel().await;
    until_idle(&child_assistant).await;
    assert_eq!(events_of(&child_assistant).last(), Some(&cancelled()));
    timeout(WAIT, async {
        while children_ended_in(&main_assistant).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the parent was never told");
    assert_eq!(
        children_ended_in(&main_assistant),
        [(child, fronde_protocol::TurnOutcome::Cancelled)]
    );
    bench.gate.notify_waiters();
}

/// A call of the hub's `tool` by the main thread's agent, with the context the gate made when
/// its turn was `turn`.
fn call_in_turn(
    bench: &Bench,
    turn: Option<u64>,
    tool: &'static str,
    arguments: Value,
) -> tokio::task::JoinHandle<Value> {
    let registry = bench.registry.clone();
    tokio::spawn(async move {
        let context = CallContext {
            caller: Caller::Thread(ThreadId::MAIN),
            topic: "conversation".into(),
            turn,
            cancelled: tokio_util::sync::CancellationToken::new(),
        };
        let output = registry.call_as(&context, tool, arguments).await;
        serde_json::from_str(&output.to_text()).unwrap()
    })
}

fn question() -> Value {
    json!({"questions": [{
        "question": "Quelle appli installer ?",
        "header": "Appli",
        "options": [
            {"label": "Mealie", "description": "Les recettes"},
            {"label": "Seerr", "description": "Les films"},
        ],
    }]})
}

fn secret() -> Value {
    json!({"label": "Mot de passe Nextcloud", "reason": "Pour lire ton agenda."})
}

/// The cards shown and closed in `assistant`'s stream, and the ends of its turns, in order.
fn cards_and_ends(assistant: &Assistant) -> Vec<Event> {
    assistant
        .log()
        .since(0)
        .into_iter()
        .map(|entry| entry.event)
        .filter(|event| {
            matches!(
                event,
                Event::Request { .. } | Event::RequestClosed { .. } | Event::TurnEnded { .. }
            )
        })
        .collect()
}

/// Waits until `assistant`'s stream satisfies `done`.
async fn wait_for_stream(assistant: &Assistant, done: impl Fn(&[Event]) -> bool) {
    timeout(WAIT, async {
        loop {
            let events: Vec<Event> = assistant
                .log()
                .since(0)
                .into_iter()
                .map(|entry| entry.event)
                .collect();
            if done(&events) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out; the stream has {:?}", assistant.log().since(0)));
}

fn turn_ended(events: &[Event]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, Event::TurnEnded { .. }))
}

/// The main thread's agent calls `tool` as its turn ends, the call first: the card is being
/// shown when the agent ends the turn. The turn's end waits for the card, then cancels it: its
/// end comes before the turn's.
async fn hub_card_shown_as_the_turn_ends_closes_before_its_end(tool: &'static str, args: Value) {
    let bench = Bench::held().await;
    let main = bench.assistant(ThreadId::MAIN).await;
    main.send("Salut".into()).await;
    // A turn is reserved before its prompt reaches the agent. Holding the announcement
    // any earlier could block prompt delivery on the same turn lock.
    wait_for_stream(&main, |events| {
        events.contains(&Event::Assistant {
            text: "Je regarde.".into(),
        })
    })
    .await;
    let turn = main.current_turn().await;
    assert!(turn.is_some());

    let shown = bench.journal.hold(Step::Announce);
    let call = call_in_turn(&bench, turn, tool, args);
    bench.journal.reached().await;
    // The card is being shown: the agent ends its turn meanwhile.
    bench.gate.notify_one();
    wait_for_stream(&main, |events| {
        events.contains(&Event::Assistant {
            text: " Voilà.".into(),
        })
    })
    .await;
    // Time enough for the turn's end to be logged, were it not waiting for the card.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !turn_ended(&cards_and_ends(&main)),
        "{:?}",
        cards_and_ends(&main)
    );
    shown.notify_one();

    let result = timeout(WAIT, call).await.unwrap().unwrap();
    assert_eq!(result["result"]["status"], "cancelled", "{result}");
    wait_for_stream(&main, turn_ended).await;
    let events = cards_and_ends(&main);
    let [
        Event::Request { id, .. },
        Event::RequestClosed {
            id: closed,
            outcome: Outcome::Cancelled,
            ..
        },
        Event::TurnEnded {
            outcome: TurnOutcome::Done,
        },
    ] = events.as_slice()
    else {
        panic!("{events:?}");
    };
    assert_eq!(id, closed);
    assert!(bench.requests.pending_by_topic().await.unwrap().is_empty());
}

/// The main thread's agent calls `tool` as its turn ends, the turn first: the turn is
/// cancelling its cards when the call comes, then has ended. Each time the call is refused, and
/// no card is shown: none is left open after the turn's end.
async fn hub_card_asked_as_the_turn_ends_is_refused(tool: &'static str, args: Value) {
    let bench = Bench::held().await;
    let main = bench.assistant(ThreadId::MAIN).await;
    main.send("Salut".into()).await;
    let turn = main.current_turn().await;
    assert!(turn.is_some());
    // A card of the turn, whose cancel the turn's end is slow to show.
    let first = call_in_turn(&bench, turn, tool, args.clone());
    let (first_id, _) = next_request(&main, 0).await;
    let closing = bench.journal.hold(Step::Close);
    bench.gate.notify_one();
    bench.journal.reached().await;
    assert!(!turn_ended(&cards_and_ends(&main)));

    // The turn is ending: the call made during it is refused at once.
    let refused = timeout(WAIT, call_in_turn(&bench, turn, tool, args.clone()))
        .await
        .expect("the call waits on a card its ending turn left open")
        .unwrap();
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("your turn ended before it could be")),
        "{refused}"
    );
    closing.notify_one();
    let result = timeout(WAIT, first).await.unwrap().unwrap();
    assert_eq!(result["result"]["status"], "cancelled", "{result}");
    wait_for_stream(&main, turn_ended).await;

    // The turn has ended: a call made during it is refused too.
    let late = timeout(WAIT, call_in_turn(&bench, turn, tool, args))
        .await
        .expect("the call waits on a card shown after its turn ended")
        .unwrap();
    assert!(
        late["error"]
            .as_str()
            .is_some_and(|error| error.contains("your turn ended before it could be")),
        "{late}"
    );
    let events = cards_and_ends(&main);
    assert_eq!(
        events[1..],
        [
            Event::RequestClosed {
                id: first_id,
                outcome: Outcome::Cancelled,
                by: None,
            },
            Event::TurnEnded {
                outcome: TurnOutcome::Done,
            },
        ],
        "{events:?}"
    );
    assert_eq!(requests_in(&main), 1);
    assert!(bench.requests.pending_by_topic().await.unwrap().is_empty());
}

#[tokio::test]
async fn user_ask_shown_as_the_turn_ends_closes_before_its_end() {
    hub_card_shown_as_the_turn_ends_closes_before_its_end("user_ask", question()).await;
}

#[tokio::test]
async fn user_ask_asked_as_the_turn_ends_is_refused() {
    hub_card_asked_as_the_turn_ends_is_refused("user_ask", question()).await;
}

#[tokio::test]
async fn user_secret_shown_as_the_turn_ends_closes_before_its_end() {
    hub_card_shown_as_the_turn_ends_closes_before_its_end("user_secret", secret()).await;
}

#[tokio::test]
async fn user_secret_asked_as_the_turn_ends_is_refused() {
    hub_card_asked_as_the_turn_ends_is_refused("user_secret", secret()).await;
}

/// Archiving a thread retires every sub-agent under it, at any depth: each agent's token is
/// refused at once.
#[tokio::test]
async fn archive_revokes_the_tokens_under_it() {
    use fronde_agent::threads::Limits;
    let bench = limited(
        Some(asking()),
        Limits {
            max_depth: 2,
            ..Limits::default()
        },
    )
    .await;
    let parent = bench.new_thread().await;
    let parent_token = bench.start(parent).await;
    let parent_client = bench.client(&parent_token, "claude-code", &[]).await;
    let child = start_child(&parent_client, TASK).await;
    next_request(&*bench.assistant(child).await, 0).await;
    let child_token = token_of(&bench, child).await;
    let child_client = bench.client(&child_token, "claude-code", &[]).await;
    let grandchild = start_child(&child_client, "Une partie de la tâche.").await;
    let grandchild_assistant = bench.assistant(grandchild).await;
    next_request(&grandchild_assistant, 0).await;
    let grandchild_token = token_of(&bench, grandchild).await;
    for token in [&parent_token, &child_token, &grandchild_token] {
        assert_eq!(bench.status(token).await, 200);
    }
    bench.threads.set_archived(parent, true).await.unwrap();
    for token in [&parent_token, &child_token, &grandchild_token] {
        assert_eq!(bench.status(token).await, 401);
    }
    for id in [child, grandchild] {
        let row = bench.threads.get(id).await.unwrap().unwrap();
        assert!(row.archived_at.is_none(), "{id} stays, not archived");
        until_idle(&*bench.assistant(id).await).await;
    }
    bench.gate.notify_waiters();
}

/// `children_per_day` counts the last 24 hours only: sub-agents started before free their
/// place.
#[tokio::test]
async fn children_per_day_forgets_the_day_before() {
    use fronde_agent::threads::Delegation;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};
    let bench = limited(
        None,
        Limits {
            children_per_day: 2,
            ..Limits::default()
        },
    )
    .await;
    let other = bench.new_thread().await;
    let mut old = Vec::new();
    for title in ["Hier", "Avant-hier"] {
        let row = bench
            .threads
            .create(StartedBy::Thread(other), Some(other), title)
            .await
            .unwrap();
        old.push(row.id.0);
    }
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let refused = call(&main, "threads_start", json!({"arguments": {"task": TASK}})).await;
    let limit = Delegation::TooManyToday { limit: 2 }.to_string();
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    // A day and an hour ago: out of the window.
    let db = fronde_db::open(&bench.data).await.unwrap();
    fronde_entity::threads::Entity::update_many()
        .col_expr(
            fronde_entity::threads::Column::CreatedAt,
            Expr::value(sea_orm::prelude::DateTimeUtc::from(
                std::time::SystemTime::now() - Duration::from_secs(25 * 3600),
            )),
        )
        .filter(fronde_entity::threads::Column::Id.is_in(old))
        .exec(&db)
        .await
        .unwrap();
    start_child(&main, TASK).await;
    bench.gate.notify_waiters();
}

/// `child_turns_per_day` counts each turn threads start in sub-agents, a `threads_send` as
/// much as a `threads_start`, over the last 24 hours.
#[tokio::test]
async fn child_turns_per_day_counts_each_send() {
    use fronde_agent::threads::Delegation;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};
    let quick = FakeScript {
        updates: vec![text_chunk("Fait.")],
        ..FakeScript::default()
    };
    let bench = limited(
        Some(quick),
        Limits {
            child_turns_per_day: 2,
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let child_assistant = bench.assistant(child).await;
    until_idle(&child_assistant).await;
    let send = json!({"arguments": {"thread": child.0, "text": "Encore."}});
    let sent = call(&main, "threads_send", send.clone()).await;
    assert_eq!(sent["result"]["status"], "running", "{sent}");
    until_idle(&child_assistant).await;
    let limit = Delegation::TooManyTurnsToday { limit: 2 }.to_string();
    assert!(limit.contains("[threads] child_turns_per_day"), "{limit}");
    let refused = call(&main, "threads_send", send.clone()).await;
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Autre."}}),
    )
    .await;
    assert_eq!(refused, json!({"error": limit}), "{refused}");
    // A day and an hour later, those turns no longer count.
    let db = fronde_db::open(&bench.data).await.unwrap();
    fronde_entity::stream_entries::Entity::update_many()
        .col_expr(
            fronde_entity::stream_entries::Column::At,
            Expr::value(sea_orm::prelude::DateTimeUtc::from(
                std::time::SystemTime::now() - Duration::from_secs(25 * 3600),
            )),
        )
        .filter(fronde_entity::stream_entries::Column::Topic.eq(format!("thread:{child}")))
        .exec(&db)
        .await
        .unwrap();
    let sent = call(&main, "threads_send", send).await;
    assert_eq!(sent["result"]["status"], "running", "{sent}");
    bench.gate.notify_waiters();
}

/// A turn a sub-agent's result started follows text the owner did not write: it may not ask
/// the owner for a secret, and the cards it shows through the hub say which sub-agent started
/// it.
#[tokio::test]
async fn a_wake_turn_asks_no_secret_and_names_its_sub_agent() {
    let quick = FakeScript {
        updates: vec![text_chunk("Fait.")],
        ..FakeScript::default()
    };
    let bench = limited(Some(quick), fronde_agent::threads::Limits::default()).await;
    let token = bench.start(ThreadId::MAIN).await;
    let main = bench.client(&token, "claude-code", &[]).await;
    let child = start_child(&main, TASK).await;
    until_idle(&*bench.assistant(child).await).await;
    // The owner's turn ends; the result's wake turn starts, and is held by its agent.
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    timeout(WAIT, async {
        loop {
            let events = events_of(&main_assistant);
            let woken = events
                .iter()
                .position(|event| matches!(event, Event::Woken { .. }));
            if let Some(woken) = woken {
                // Once the wake turn started, the gate is left alone: notifying it would end
                // the very turn the test needs open. Its first chunk shown, the agent waits
                // at the gate.
                if events[woken..]
                    .iter()
                    .any(|event| matches!(event, Event::Assistant { .. }))
                {
                    return;
                }
            } else {
                // Only the owner's turn is held so far: release it.
                bench.gate.notify_waiters();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the wake turn never started");
    let refused = call(&main, "user_secret", json!({"arguments": secret()})).await;
    assert_eq!(
        refused,
        json!({"error": fronde_agent::assistant::SecretInWake.to_string()}),
        "{refused}"
    );
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("started by a sub-agent's result"),
        "{refused}"
    );
    // Nor an integration's setup, which only an admin grants, for good: the threads refuse its
    // card through the bridge, before anything is shown.
    let shown = requests_in(&main_assistant);
    let refused = call(
        &main,
        "integrations_request_setup",
        json!({"arguments": {"integration": "echo"}}),
    )
    .await;
    assert_eq!(
        refused,
        json!({"error": fronde_agent::assistant::LastingInWake.to_string()}),
        "{refused}"
    );
    assert_eq!(requests_in(&main_assistant), shown, "no card was shown");
    let before = main_assistant.log().last_seq();
    let asked = call_in_background(&main, "user_ask", question());
    let (id, seq) = next_request(&main_assistant, before).await;
    let entry = main_assistant
        .log()
        .since(seq - 1)
        .into_iter()
        .next()
        .unwrap();
    let Event::Request { woken_by, .. } = entry.event else {
        panic!("{entry:?}");
    };
    assert_eq!(
        woken_by,
        Some(fronde_protocol::WokenBy {
            thread: child,
            title: fronde_protocol::first_title(TASK),
        })
    );
    bench.requests.cancel(id).await.unwrap();
    asked.await.unwrap();
    bench.gate.notify_waiters();
}

/// `browser_type` with a `secret_ref` goes past the turn check only in a running turn that no
/// sub-agent's result started, as the real threads tell it: not between turns (a command left in
/// the background calls then), not in a wake's turn.
#[tokio::test]
async fn a_secret_ref_is_typed_only_in_a_turn_the_owner_started() {
    let quick = FakeScript {
        updates: vec![text_chunk("Fait.")],
        ..FakeScript::default()
    };
    let bench = limited(Some(quick), fronde_agent::threads::Limits::default()).await;
    let token = bench.start(ThreadId::MAIN).await;
    let main = bench.client(&token, "claude-code", &[]).await;
    let typing = json!({"arguments": {"name": "browser_type", "arguments":
        {"tab": 1, "selector": "#pw", "secret_ref": "sr_AAAAAAAAAAAAAAAAAAAAAA"}}});
    let refused_for_the_turn = |answer: &Value| {
        answer["error"]
            .as_str()
            .is_some_and(|error| error.contains("works only in a running turn"))
    };

    // The owner's turn: the call goes on to the browser, of which there is none.
    let answer = call(&main, "use_tool", typing.clone()).await;
    assert!(!refused_for_the_turn(&answer), "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("browser"),
        "{answer}"
    );

    let child = start_child(&main, TASK).await;
    until_idle(&*bench.assistant(child).await).await;
    let main_assistant = bench.assistant(ThreadId::MAIN).await;
    until_woken(&bench, ThreadId::MAIN, child).await;
    // `until_woken` may have let the wake's turn end: no turn runs, and the token still works.
    timeout(WAIT, async {
        while main_assistant.current_turn().await.is_some() {
            bench.gate.notify_waiters();
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turns never ended");
    let answer = call(&main, "use_tool", typing.clone()).await;
    assert!(refused_for_the_turn(&answer), "no running turn: {answer}");

    // A second sub-agent's result starts a wake's turn, held open. The thread's agent process
    // serves its turns one after the other, with one token.
    main_assistant.send("Encore".into()).await;
    timeout(WAIT, async {
        while main_assistant.current_turn().await.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the owner's second turn never started");
    let child = start_child(&main, "Mesure la fenêtre.").await;
    until_idle(&*bench.assistant(child).await).await;
    let before = main_assistant.log().last_seq();
    timeout(WAIT, async {
        loop {
            let entries = main_assistant.log().since(before);
            let woken = entries
                .iter()
                .position(|entry| matches!(entry.event, Event::Woken { .. }));
            match woken {
                Some(woken)
                    if entries[woken..]
                        .iter()
                        .any(|entry| matches!(entry.event, Event::Assistant { .. })) =>
                {
                    return;
                }
                Some(_) => {}
                None => bench.gate.notify_waiters(),
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the wake turn never started");
    assert!(main_assistant.current_turn().await.is_some());
    let answer = call(&main, "use_tool", typing).await;
    assert!(refused_for_the_turn(&answer), "a wake's turn: {answer}");
    bench.gate.notify_waiters();
}

/// Both guarded windows read, the 5-hour one at `session` and the weekly one at `weekly`,
/// resetting at `resets_at`.
fn reading(
    session: f64,
    weekly: f64,
    resets_at: chrono::DateTime<chrono::Utc>,
) -> Vec<fronde_protocol::usage::Window> {
    use fronde_protocol::usage::{LimitStatus, Window, WindowKind};
    [(WindowKind::Session, session), (WindowKind::Weekly, weekly)]
        .into_iter()
        .map(|(kind, used)| Window {
            kind,
            used: Some(used),
            status: Some(LimitStatus::Allowed),
            resets_at: Some(resets_at),
            as_of: chrono::Utc::now(),
            reset_since_reading: false,
        })
        .collect()
}

/// The reserve is Fronde's: an agent calling `threads_start` or `threads_send` through the hub,
/// in a turn the owner's own message started, is refused past the line with the setting named,
/// and nothing starts.
#[tokio::test]
async fn reserve_refusal_is_server_side() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    // Its turn held open: the reserve is checked before whether the sub-agent is busy.
    let child = start_child(&main, TASK).await;
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("claude", reading(0.75, 0.2, resets_at));
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de plus."}}),
    )
    .await;
    let expected = "the owner's reserve of the 5-hour window is reached (75 % used, 30 % kept for \
                    the owner, the setting [threads] reserve); it resets at 2100-01-01 00:00 UTC; \
                    sub-agents cannot start or get messages on this account until then: do the \
                    task yourself, tell the user, or start it on another account of the provider \
                    (see `accounts` in threads_list)";
    assert_eq!(refused, json!({"error": expected}), "{refused}");
    let refused = call(
        &main,
        "threads_send",
        json!({"arguments": {"thread": child.0, "text": "Encore."}}),
    )
    .await;
    assert_eq!(refused, json!({"error": expected}), "{refused}");
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    bench.gate.notify_waiters();
}

async fn wait_for_connected(threads: &Threads, thread: ThreadId) {
    let assistant = threads.assistant(thread).await.unwrap().unwrap();
    let mut changes = threads.changes();
    timeout(WAIT, async {
        while !assistant.agent_running() {
            changes.changed().await.unwrap();
        }
    })
    .await
    .expect("the agent never connected");
}

/// `threads_list` tells an agent whether background work may run on each provider before it
/// tries: unknown without a reading, allowed below the line, paused until the reset past it.
#[tokio::test]
async fn threads_list_says_whether_background_may_run() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    wait_for_connected(&bench.threads, ThreadId::MAIN).await;
    let background = |listed: &Value| listed["result"]["providers"][0]["background"].clone();
    let listed = call(&main, "threads_list", json!({})).await;
    assert_eq!(background(&listed), "unknown", "{listed}");
    // The caller's own account, whose reserve it reads.
    assert_eq!(listed["result"]["providers"][0]["account"], "claude");
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("claude", reading(0.1, 0.2, resets_at));
    let listed = call(&main, "threads_list", json!({})).await;
    assert_eq!(background(&listed), "allowed", "{listed}");
    let accounts = listed["result"]["accounts"].as_array().unwrap();
    assert_eq!(
        accounts,
        &[
            json!({
                "name": "claude", "provider": "claude", "default": true,
                "background": "allowed (headroom 50%)", "running": 1, "idle": 0, "queued": 0,
                "windows": [
                    {"kind": "session", "used": 10, "resets_at": "2100-01-01T00:00:00Z"},
                    {"kind": "weekly", "used": 20, "resets_at": "2100-01-01T00:00:00Z"}
                ]
            }),
            json!({
                "name": "other", "provider": "codex", "default": true,
                "background": "unknown", "running": 0, "idle": 0, "queued": 0, "windows": []
            }),
            json!({
                "name": "work", "provider": "claude", "default": false,
                "background": "unknown", "running": 0, "idle": 0, "queued": 0, "windows": []
            })
        ]
    );

    bench.usage.record(
        "claude",
        reading(0.1, 0.95, resets_at + chrono::TimeDelta::hours(1)),
    );
    let listed = call(&main, "threads_list", json!({})).await;
    assert_eq!(
        background(&listed),
        "paused until 2100-01-01 01:00 UTC",
        "{listed}"
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn threads_start_checks_and_uses_the_account() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    for name in ["other", "missing"] {
        let refused = call(
            &main,
            "threads_start",
            json!({"arguments": {"task": TASK, "account": name, "provider": "claude"}}),
        )
        .await;
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains(&format!("account {name:?} is not configured for claude")),
            "{refused}"
        );
    }
    // The team policy selects the account of a task with a kind.
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "account": "work", "kind": "lookup"}}),
    )
    .await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("Omit provider, account and model"),
        "{refused}"
    );
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());

    let arguments = json!({"arguments": {
        "task": TASK, "account": "  work  ", "client_request_id": "account-choice"
    }});
    let started = call(&main, "threads_start", arguments.clone()).await;
    let child = ThreadId(started["result"]["thread"].as_i64().unwrap());
    assert_eq!(
        bench
            .threads
            .get(child)
            .await
            .unwrap()
            .unwrap()
            .account
            .as_deref(),
        Some("work")
    );
    wait_for_connected(&bench.threads, child).await;
    assert_eq!(sign_ins_of(&bench, child), [on("work", WORK_TOKEN)]);
    let repeated = call(&main, "threads_start", arguments).await;
    assert_eq!(repeated["result"]["thread"], child.0);
    let refused = call(
        &main, "threads_start",
        json!({"arguments": {"task": TASK, "account": "claude", "client_request_id": "account-choice"}}),
    ).await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("already started")
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn command_line_accounts_prints_live_usage() {
    let bench = held_bench().await;
    bench.start(ThreadId::MAIN).await;
    wait_for_connected(&bench.threads, ThreadId::MAIN).await;
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("claude", reading(0.42, 0.18, resets_at));
    for json in [false, true] {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
        command
            .arg("accounts")
            .env("FRONDE_URL", format!("http://{}", bench.addr))
            .env("FRONDE_HUB_TOKEN", TOKEN)
            .env_remove("FRONDE_LOG")
            .kill_on_drop(true);
        if json {
            command.arg("--json");
        }
        let output = timeout(WAIT, command.output()).await.unwrap().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let output = String::from_utf8(output.stdout).unwrap();
        if json {
            let accounts: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(accounts[0]["name"], "claude");
            assert_eq!(accounts[0]["windows"][0]["used"], 42);
            assert_eq!(accounts[0]["running"], 1);
            assert_eq!(accounts[2]["name"], "work");
        } else {
            assert_eq!(output.lines().count(), 3);
            assert!(
                output.contains(
                    "claude (claude, default), session 42% (resets 2100-01-01T00:00:00Z)"
                ),
                "{output}"
            );
            assert!(
                output.contains("background allowed (headroom 28%), 1 running, 0 idle, 0 queued"),
                "{output}"
            );
        }
    }
    bench.gate.notify_waiters();
}

/// Every account is visible before a reading, with default readings first once available.
#[tokio::test]
async fn usage_includes_all_accounts() {
    let bench = bench(FakeScript::default()).await;
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    let message = fronde::usage_message(&bench.threads).unwrap();
    let encoded = serde_json::to_value(&message).unwrap();
    assert_eq!(encoded["usage"], json!([]));
    assert_eq!(
        encoded["accounts"][1],
        json!({
            "account": "other", "provider": "codex", "running": 0, "idle": 0, "queued": 0
        })
    );
    assert_eq!(encoded["accounts"][2]["account"], "work");

    let work = reading(0.3, 0.3, resets_at);
    bench.usage.record("work", work.clone());
    let windows = reading(0.42, 0.18, resets_at);
    bench.usage.record("claude", windows.clone());
    let Some(fronde_protocol::ServerMsg::Usage { reserve, usage, .. }) =
        fronde::usage_message(&bench.threads)
    else {
        panic!("expected usage for both accounts");
    };
    assert_eq!(reserve, 30);
    assert_eq!(usage.len(), 2);
    assert_eq!(usage[0].account, "claude");
    assert_eq!(usage[0].windows, windows);
    assert_eq!(usage[1].account, "work");
    assert_eq!(usage[1].windows, work);
}

/// The reserve is each account's: `claude` past its line stops the background work of its
/// threads and not that of `work`'s, whose own line stops them alone.
#[tokio::test]
async fn reserve_is_per_account() {
    let bench = held_bench().await;
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("claude", reading(0.75, 0.2, resets_at));
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let work = bench.new_thread().await;
    set_pick(&bench, work, "work").await;
    let client = bench
        .client(&bench.start(work).await, "claude-code", &[])
        .await;
    let refused = call(&main, "threads_start", json!({"arguments": {"task": TASK}})).await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("reserve of the 5-hour window"),
        "{refused}"
    );
    // `work` has no reading: `claude`'s says nothing of it.
    start_child(&client, TASK).await;
    let listed = call(&client, "threads_list", json!({})).await;
    assert_eq!(listed["result"]["providers"][0]["account"], "work");
    assert_eq!(listed["result"]["providers"][0]["background"], "unknown");

    // The window of `claude` starts again, `work` is past its line.
    let later = resets_at + chrono::TimeDelta::hours(5);
    bench.usage.record("claude", reading(0.1, 0.2, later));
    bench.usage.record("work", reading(0.8, 0.2, later));
    let refused = call(
        &client,
        "threads_start",
        json!({"arguments": {"task": TASK}}),
    )
    .await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("reserve of the 5-hour window"),
        "{refused}"
    );
    let listed = call(&client, "threads_list", json!({})).await;
    assert_eq!(
        listed["result"]["providers"][0]["background"],
        "paused until 2100-01-01 05:00 UTC"
    );
    start_child(&main, TASK).await;
    assert_eq!(children_of(&bench, work).await.len(), 1);
    assert_eq!(children_of(&bench, ThreadId::MAIN).await.len(), 1);
    bench.gate.notify_waiters();
}

/// A caller can use the default account when an explicit choice is past its reserve.
#[tokio::test]
async fn threads_start_refuses_an_explicit_account_past_its_reserve() {
    let bench = held_bench().await;
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("work", reading(0.8, 0.2, resets_at));
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;

    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "account": "work"}}),
    )
    .await;
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("reserve of the 5-hour window"), "{refused}");
    assert!(
        error.contains(
            "start it on another account of the provider (see `accounts` in threads_list)"
        ),
        "{refused}"
    );
    assert!(children_of(&bench, ThreadId::MAIN).await.is_empty());

    let started = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "account": "  "}}),
    )
    .await;
    let child = ThreadId(started["result"]["thread"].as_i64().unwrap());
    wait_for_connected(&bench.threads, child).await;
    assert_eq!(sign_ins_of(&bench, child), [on("claude", ALIX_TOKEN)]);
    bench.gate.notify_waiters();
}

/// A sub-agent's result is held by the reserve line of its thread's account, whatever another
/// account reads: it waits for the next message, and wakes nothing.
#[tokio::test]
async fn wake_is_held_by_its_accounts_reserve() {
    let bench = held_parent(FakeScript::default()).await;
    let work = bench.new_thread().await;
    set_pick(&bench, work, "work").await;
    let client = bench
        .client(&bench.start(work).await, "claude-code", &[])
        .await;
    let child = start_child(&client, TASK).await;
    let assistant = bench.assistant(work).await;
    // The sub-agent ends during the held turn: its result waits for that turn's end.
    timeout(WAIT, async {
        while !events_of(&assistant)
            .iter()
            .any(|event| matches!(event, Event::ChildEnded { thread, .. } if *thread == child))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent never ended");
    let resets_at = chrono::DateTime::from_timestamp(4_102_444_800, 0).unwrap();
    bench.usage.record("claude", reading(0.1, 0.1, resets_at));
    bench.usage.record("work", reading(0.8, 0.1, resets_at));
    bench.gate.notify_waiters();
    let held = |events: &[Event]| {
        events.iter().any(|event| {
            matches!(
                event,
                Event::WakesHeld {
                    reason: fronde_protocol::HoldReason::Reserve { .. },
                    ..
                }
            )
        })
    };
    timeout(WAIT, async {
        while !held(&events_of(&assistant)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never held: {:?}", events_of(&assistant)));
    assert!(
        !events_of(&assistant)
            .iter()
            .any(|event| matches!(event, Event::Woken { .. })),
        "{:?}",
        events_of(&assistant)
    );
}

/// The daily counts that stand in for a reading are each account's: the sub-agents and their
/// turns on one account never use up another's.
#[tokio::test]
async fn daily_counts_are_per_account() {
    use fronde_agent::threads::{Delegation, Limits};
    let bench = limited(
        None,
        Limits {
            children_per_day: 2,
            ..Limits::default()
        },
    )
    .await;
    // One sub-agent on `claude` today, and two on `work`: the count of `claude` is 1.
    let other = bench.new_thread().await;
    let on_work = bench.new_thread().await;
    set_pick(&bench, on_work, "work").await;
    for parent in [other, on_work, on_work] {
        bench
            .threads
            .create(StartedBy::Thread(parent), Some(parent), "Hier")
            .await
            .unwrap();
    }
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    start_child(&main, TASK).await;
    // Now two on `claude`: the next is refused.
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    assert_eq!(
        refused,
        json!({"error": Delegation::TooManyToday { limit: 2 }.to_string()})
    );
    let client = bench
        .client(&bench.start(on_work).await, "claude-code", &[])
        .await;
    let refused = call(
        &client,
        "threads_start",
        json!({"arguments": {"task": "Une de trop."}}),
    )
    .await;
    assert_eq!(
        refused,
        json!({"error": Delegation::TooManyToday { limit: 2 }.to_string()})
    );
    bench.gate.notify_waiters();

    // The turns of sub-agents too.
    let bench = limited(
        None,
        Limits {
            child_turns_per_day: 1,
            ..Limits::default()
        },
    )
    .await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    start_child(&main, TASK).await;
    let refused = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": "Encore."}}),
    )
    .await;
    assert_eq!(
        refused,
        json!({"error": Delegation::TooManyTurnsToday { limit: 1 }.to_string()})
    );
    let on_work = bench.new_thread().await;
    set_pick(&bench, on_work, "work").await;
    let client = bench
        .client(&bench.start(on_work).await, "claude-code", &[])
        .await;
    start_child(&client, TASK).await;
    bench.gate.notify_waiters();
}

/// A setup card is tied to its call: the client cutting the call cancels the card at once,
/// and the turn goes on.
#[tokio::test]
async fn a_cut_setup_call_cancels_its_card() {
    let bench = Bench::held().await;
    let token = bench.start(ThreadId::MAIN).await;
    let main = bench.client(&token, "claude-code", &[]).await;
    let assistant = bench.assistant(ThreadId::MAIN).await;
    let before = assistant.log().last_seq();
    let mut asked = Box::pin(
        main.peer().call_tool_once(
            CallToolRequestParams::new("integrations_request_setup")
                .with_arguments(json!({"integration": "echo"}).as_object().unwrap().clone()),
        ),
    );
    let (id, _) = tokio::select! {
        ended = &mut asked => panic!("the call ended before its card was shown: {ended:?}"),
        shown = next_request(&assistant, before) => shown,
    };
    // The client gives up: dropping the call sends `notifications/cancelled`.
    drop(asked);
    timeout(WAIT, async {
        while !assistant.log().since(0).iter().any(|entry| {
            matches!(
                entry.event,
                Event::RequestClosed { id: closed, outcome: Outcome::Cancelled, .. } if closed == id
            )
        }) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the card was not cancelled");
    assert_eq!(
        bench.requests.answer(id, Response::Decline, "alix").await,
        Err(fronde_requests::Refusal::Closed)
    );
    assert!(assistant.current_turn().await.is_some(), "the turn goes on");
    bench.gate.notify_waiters();
}

/// A sub-agent follows its parent's task, not the owner's words: it cannot ask the admin to set
/// up an integration, whatever its turn.
#[tokio::test]
async fn a_sub_agent_cannot_ask_for_a_setup() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let assistant = bench.assistant(child).await;
    timeout(WAIT, async {
        while assistant.current_turn().await.is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent's turn never started");
    let refused = call(
        &child_client,
        "integrations_request_setup",
        json!({"arguments": {"integration": "echo"}}),
    )
    .await;
    assert_eq!(
        refused,
        json!({"error": fronde_agent::assistant::AdminFromSubAgent.to_string()}),
        "{refused}"
    );
    assert_eq!(requests_in(&assistant), 0, "no card was shown");
    bench.gate.notify_waiters();
}

/// Whether `found`, what `search_tools` returned, lists the integration `name`.
fn lists_integration(found: &Value, name: &str) -> bool {
    found["result"]
        .as_array()
        .is_some_and(|items| items.iter().any(|item| item["integration"] == name))
}

/// `search_tools` tells only the agent of a thread the owner talks to of the integrations it
/// may set up: a sub-agent, which cannot, is not told.
#[tokio::test]
async fn search_tools_lists_no_integration_to_a_sub_agent() {
    let bench = held_bench().await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let need = json!({"arguments": {"need": "echo some text"}});
    let found = call(&main, "search_tools", need.clone()).await;
    assert!(lists_integration(&found, "echo"), "{found}");
    let child = start_child(&main, TASK).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let found = call(&child_client, "search_tools", need).await;
    assert!(!lists_integration(&found, "echo"), "{found}");
    assert!(
        !found.to_string().contains("integrations_request_setup"),
        "{found}"
    );
    bench.gate.notify_waiters();
}

/// The confirmation a setup asks once its turn ended is refused, as any card of that turn
/// would be: nothing is kept or set up.
#[tokio::test]
async fn a_setup_confirmation_after_the_turn_ended_is_refused() {
    use fronde_protocol::{FieldValue, SecretAnswer};
    const OTHER: &str = "https://dav.example.org/calendars/alix/";
    let bench = Bench::held().await;
    let main = bench.assistant(ThreadId::MAIN).await;
    main.send("Salut".into()).await;
    let turn = main.current_turn().await;
    assert!(turn.is_some());
    let asked = call_in_turn(
        &bench,
        turn,
        "integrations_request_setup",
        json!({"integration": "calendar", "prefill": {"events_url": "https://cloud.example/dav/"}}),
    );
    let (id, _) = next_request(&main, 0).await;
    // The answer's end is held, so the call waits for it while the turn ends.
    let closing = bench.journal.hold(Step::Close);
    let answer = Response::Form {
        values: [
            ("events_url".to_owned(), FieldValue::Text(OTHER.into())),
            ("reminders_url".to_owned(), FieldValue::Text(OTHER.into())),
            (
                "caldav.username".to_owned(),
                FieldValue::Text("alix".into()),
            ),
            (
                "caldav.secret".to_owned(),
                FieldValue::Secret(SecretAnswer {
                    secret: SecretValue::new(CANARY.into()),
                }),
            ),
            ("allow.local".to_owned(), FieldValue::Toggle(false)),
        ]
        .into(),
    };
    let answering = tokio::spawn({
        let requests = bench.requests.clone();
        async move { requests.answer(id, answer, "alix").await }
    });
    bench.journal.reached().await;
    bench.gate.notify_one();
    timeout(WAIT, async {
        while main.current_turn().await.is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turn never ended");
    closing.notify_one();
    answering.await.unwrap().unwrap();
    let refused = timeout(WAIT, asked).await.unwrap().unwrap();
    let error = refused["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("confirmation could not be asked") && error.contains("turn ended"),
        "{refused}"
    );
    wait_for_stream(&main, turn_ended).await;
    assert_eq!(requests_in(&main), 1, "no confirmation was shown");
    assert_eq!(
        bench
            .requests
            .stored_origin("calendar_caldav")
            .await
            .unwrap(),
        None
    );
}

/// A usage reading is kept under the account of the thread whose agent sent it.
#[tokio::test]
async fn readings_go_to_the_thread_account() {
    let now = chrono::Utc::now().timestamp();
    let bench = bench(FakeScript {
        updates: vec![
            text_chunk("Bonjour"),
            fronde_agent::fake::usage_update(json!({
                "status": "allowed",
                "resetsAt": now + 7200,
                "rateLimitType": "five_hour",
                "utilization": 0.42,
                "unifiedWindows": {
                    "five_hour": {"utilization": 0.42, "resetsAt": now + 7200, "status": "allowed"},
                    "seven_day": {"utilization": 0.18, "resetsAt": now + 86400, "status": "allowed"}
                }
            })),
        ],
        ..FakeScript::default()
    })
    .await;
    let work = bench.new_thread().await;
    set_pick(&bench, work, "work").await;
    bench.start(work).await;
    timeout(WAIT, async {
        while bench.usage.get("work").is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no reading under its account");
    assert!(bench.usage.get("claude").is_none());
}

/// [`held_bench`] with `budget`.
async fn held_with(budget: Budget) -> Bench {
    let gate = Arc::new(Notify::new());
    let mut bench = bench_with(held(&gate), None, budget).await;
    bench.gate = gate;
    bench
}

/// Sets thread `id`'s stored account in the bench's database, behind the threads' back: a pick
/// made in an earlier run.
async fn set_pick(bench: &Bench, id: ThreadId, account: &str) {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, sea_query::Expr};
    let db = fronde_db::open(&bench.data).await.unwrap();
    fronde_entity::threads::Entity::update_many()
        .col_expr(
            fronde_entity::threads::Column::Account,
            Expr::value(account.to_owned()),
        )
        .filter(fronde_entity::threads::Column::Id.eq(id.0))
        .exec(&db)
        .await
        .unwrap();
}

/// The accounts and tokens thread `id`'s agent starts signed in with, in order.
fn sign_ins_of(bench: &Bench, id: ThreadId) -> Vec<(String, Option<String>)> {
    bench
        .sign_ins
        .lock()
        .unwrap()
        .iter()
        .filter(|(thread, ..)| *thread == id)
        .map(|(_, account, token)| (account.clone(), token.clone()))
        .collect()
}

fn on(account: &str, token: &str) -> (String, Option<String>) {
    (account.to_owned(), Some(token.to_owned()))
}

/// The refusal `error` is, if it is one of the threads'.
fn refusal(error: &anyhow::Error) -> Option<&fronde_agent::threads::Refusal> {
    error.downcast_ref::<fronde_agent::threads::Refusal>()
}

/// A thread that never picked an account, a row from before picks among them, runs on the
/// default.
#[tokio::test]
async fn null_account_is_the_default() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    assert_eq!(
        bench.threads.get(thread).await.unwrap().unwrap().account,
        None
    );
    bench.start(thread).await;
    assert_eq!(sign_ins_of(&bench, thread), [on("claude", ALIX_TOKEN)]);
    bench.gate.notify_waiters();
}

/// A thread put on another account signs in with that account's token, and its row keeps the
/// pick.
#[tokio::test]
async fn picked_account_signs_in() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap();
    assert_eq!(
        bench.threads.get(thread).await.unwrap().unwrap().account,
        Some("work".into())
    );
    bench.start(thread).await;
    assert_eq!(sign_ins_of(&bench, thread), [on("work", WORK_TOKEN)]);
    assert!(!bench.reads.lock().unwrap().contains(&ALIX_TOKEN.to_owned()));
    bench.gate.notify_waiters();
}

/// A whole tree runs on its root's account: a sub-agent and its own sub-agent of a thread on
/// `work` copy the pick, and each of their starts reads `work`'s token.
#[tokio::test]
async fn child_runs_on_its_root_account() {
    let bench = held_with(Budget {
        max_running: 8,
        limits: Limits {
            max_depth: 2,
            ..Limits::default()
        },
        ..Budget::default()
    })
    .await;
    let thread = bench.new_thread().await;
    bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap();
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    let child = start_child(&client, TASK).await;
    let child_client = bench
        .client(&token_of(&bench, child).await, "claude-code", &[])
        .await;
    let grandchild = start_child(&child_client, TASK).await;
    token_of(&bench, grandchild).await;
    for id in [thread, child, grandchild] {
        let row = bench.threads.get(id).await.unwrap().unwrap();
        assert_eq!(row.account.as_deref(), Some("work"), "thread {id}");
        assert_eq!(bench.threads.account(&row).as_deref(), Some("work"));
        assert_eq!(
            sign_ins_of(&bench, id),
            [on("work", WORK_TOKEN)],
            "thread {id}"
        );
    }
    assert!(!bench.reads.lock().unwrap().contains(&ALIX_TOKEN.to_owned()));
    bench.gate.notify_waiters();
}

/// A pick no longer configured runs on the default; the row keeps it, so that an account put
/// back in the file serves the thread again.
#[tokio::test]
async fn a_removed_pick_runs_on_the_default() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    set_pick(&bench, thread, "removed").await;
    bench.start(thread).await;
    assert_eq!(sign_ins_of(&bench, thread), [on("claude", ALIX_TOKEN)]);
    let row = bench.threads.get(thread).await.unwrap().unwrap();
    assert_eq!(row.account.as_deref(), Some("removed"));
    assert_eq!(bench.threads.account(&row).as_deref(), Some("claude"));
    bench.gate.notify_waiters();
}

/// A switch moves the root and every thread under it at once, and back to the default.
#[tokio::test]
async fn switch_moves_the_tree() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    let child = bench
        .threads
        .create(StartedBy::Thread(thread), Some(thread), "Mesurer")
        .await
        .unwrap()
        .id;
    let grandchild = bench
        .threads
        .create(StartedBy::Thread(child), Some(child), "Compter")
        .await
        .unwrap()
        .id;
    let other = bench.new_thread().await;
    let accounts = || async {
        let mut found = Vec::new();
        for id in [thread, child, grandchild, other] {
            found.push(bench.threads.get(id).await.unwrap().unwrap().account);
        }
        found
    };
    bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap();
    let work = Some("work".to_owned());
    assert_eq!(accounts().await, [work.clone(), work.clone(), work, None]);
    // A sub-agent made after the switch copies it.
    let late = bench
        .threads
        .create(StartedBy::Thread(thread), Some(thread), "Plus tard")
        .await
        .unwrap()
        .id;
    assert_eq!(
        bench.threads.get(late).await.unwrap().unwrap().account,
        Some("work".into())
    );
    bench.threads.set_account(thread, None).await.unwrap();
    assert_eq!(accounts().await, [None, None, None, None]);
    assert_eq!(
        bench.threads.get(late).await.unwrap().unwrap().account,
        None
    );
}

/// No switch while a turn runs in the tree, the root's or a sub-agent's waiting for an agent:
/// the turn keeps the account it started on, and nothing changes.
#[tokio::test]
async fn switch_refused_while_a_turn_runs() {
    let gate = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let script = FakeScript {
        paused: Some(paused.clone()),
        ..held(&gate)
    };
    let budget = Budget {
        max_running: 1,
        ..Budget::default()
    };
    let mut bench = bench_with(script, None, budget).await;
    bench.gate = gate;
    let thread = bench.new_thread().await;
    let child = bench
        .threads
        .create(StartedBy::Thread(thread), Some(thread), "Mesurer")
        .await
        .unwrap()
        .id;
    bench.start(thread).await;
    let refused = bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap_err();
    assert_eq!(
        refusal(&refused),
        Some(&fronde_agent::threads::Refusal::Busy)
    );
    // Released only once the agent waits at the gate: an earlier release would be lost.
    timeout(WAIT, paused.acquire())
        .await
        .expect("the turn was never held")
        .unwrap()
        .forget();
    bench.gate.notify_waiters();
    until_idle(&*bench.assistant(thread).await).await;
    // Another thread holds the only agent: the sub-agent's turn waits for it.
    bench.start(bench.new_thread().await).await;
    let assistant = bench.assistant(child).await;
    assistant.send(TASK.into()).await;
    timeout(WAIT, async {
        while assistant.status() != fronde_protocol::ThreadStatus::Queued {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent's turn never queued");
    let refused = bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap_err();
    assert_eq!(
        refusal(&refused),
        Some(&fronde_agent::threads::Refusal::Busy)
    );
    for id in [thread, child] {
        assert_eq!(bench.threads.get(id).await.unwrap().unwrap().account, None);
    }
    bench.gate.notify_waiters();
}

/// A switch stops the tree's idle agents; the next message starts on the new account, resuming
/// the same session in the same home.
#[tokio::test]
async fn switch_stops_idle_agents_and_resumes_the_session() {
    let bench = bench_with(
        FakeScript {
            resume: true,
            ..FakeScript::default()
        },
        None,
        many(),
    )
    .await;
    let thread = bench.new_thread().await;
    let first = bench.start(thread).await;
    let assistant = bench.assistant(thread).await;
    until_idle(&assistant).await;
    assert!(assistant.agent_running());
    bench
        .threads
        .set_account(thread, Some("work"))
        .await
        .unwrap();
    assert!(!assistant.agent_running(), "the agent kept running");
    assert_eq!(bench.status(&first).await, 401);
    bench.start(thread).await;
    until_idle(&assistant).await;
    assert_eq!(
        sign_ins_of(&bench, thread),
        [on("claude", ALIX_TOKEN), on("work", WORK_TOKEN)]
    );
    let specs: Vec<AgentSpec> = bench
        .specs
        .lock()
        .unwrap()
        .iter()
        .filter(|spec| spec.thread == thread)
        .cloned()
        .collect();
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[0].home, specs[1].home);
    assert_eq!(specs[0].cwd, specs[1].cwd);
    let fakes = bench.fakes.lock().unwrap().clone();
    let resumed = &fakes.last().unwrap().record().resumes;
    assert_eq!(
        &*resumed[0].session_id.0,
        fronde_agent::fake::FAKE_SESSION_ID
    );
}

/// A root account switch replaces an explicit sub-agent account and stops its idle agent.
#[tokio::test]
async fn switch_moves_a_sub_agent_with_an_explicit_account() {
    let bench = held_parent(FakeScript {
        resume: true,
        ..FakeScript::default()
    })
    .await;
    let root = bench.new_thread().await;
    let main = bench
        .client(&bench.start(root).await, "claude-code", &[])
        .await;
    let started = call(
        &main,
        "threads_start",
        json!({"arguments": {"task": TASK, "account": "work", "wait": true}}),
    )
    .await;
    assert_eq!(started["result"]["status"], "done", "{started}");
    let child = ThreadId(started["result"]["thread"].as_i64().unwrap());
    let assistant = bench.assistant(child).await;
    until_idle(&assistant).await;
    assert!(assistant.agent_running());
    assert_eq!(sign_ins_of(&bench, child), [on("work", WORK_TOKEN)]);

    bench.gate.notify_one();
    until_idle(&*bench.assistant(root).await).await;
    bench
        .threads
        .set_account(root, Some("claude"))
        .await
        .unwrap();
    let row = bench.threads.get(child).await.unwrap().unwrap();
    assert_eq!(row.account.as_deref(), Some("claude"));
    assert!(!assistant.agent_running());

    let main = bench
        .client(&bench.start(root).await, "claude-code", &[])
        .await;
    let sent = call(
        &main,
        "threads_send",
        json!({"arguments": {"thread": child, "text": "Et une autre ?", "wait": true}}),
    )
    .await;
    assert_eq!(sent["result"]["status"], "done", "{sent}");
    assert_eq!(
        sign_ins_of(&bench, child),
        [on("work", WORK_TOKEN), on("claude", ALIX_TOKEN)]
    );
    bench.gate.notify_one();
    until_idle(&*bench.assistant(root).await).await;
}

/// A switch names a configured account: any other name is refused, and the row stays as it
/// was.
#[tokio::test]
async fn switch_only_to_a_configured_account() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    for account in ["nope", ""] {
        let error = bench
            .threads
            .set_account(thread, Some(account))
            .await
            .unwrap_err();
        assert_eq!(
            refusal(&error),
            Some(&fronde_agent::threads::Refusal::UnknownAccount)
        );
    }
    assert_eq!(
        bench.threads.get(thread).await.unwrap().unwrap().account,
        None
    );
}

/// A sub-agent follows its conversation's account: it is never switched on its own.
#[tokio::test]
async fn sub_agent_cannot_switch() {
    let bench = held_with(many()).await;
    let thread = bench.new_thread().await;
    let child = bench
        .threads
        .create(StartedBy::Thread(thread), Some(thread), "Mesurer")
        .await
        .unwrap()
        .id;
    let error = bench
        .threads
        .set_account(child, Some("work"))
        .await
        .unwrap_err();
    assert_eq!(
        refusal(&error),
        Some(&fronde_agent::threads::Refusal::SubAgent)
    );
    assert_eq!(
        bench.threads.get(child).await.unwrap().unwrap().account,
        None
    );
}

/// The daily counts of sub-agents go to the account each runs on: those of a thread on `work`
/// count on `work`, never on the default.
#[tokio::test]
async fn daily_counts_follow_the_row_account() {
    let bench = held_with(Budget {
        max_running: 8,
        limits: Limits {
            children_per_day: 1,
            ..Limits::default()
        },
        ..Budget::default()
    })
    .await;
    // A thread on `work` starts the day's one sub-agent there.
    let first = bench.new_thread().await;
    bench
        .threads
        .set_account(first, Some("work"))
        .await
        .unwrap();
    let client = bench
        .client(&bench.start(first).await, "claude-code", &[])
        .await;
    let child = start_child(&client, TASK).await;
    token_of(&bench, child).await;
    assert_eq!(sign_ins_of(&bench, child), [on("work", WORK_TOKEN)]);
    // The default has its own count.
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    start_child(&main, TASK).await;
    // Another thread on `work` finds the day's count spent.
    let second = bench.new_thread().await;
    bench
        .threads
        .set_account(second, Some("work"))
        .await
        .unwrap();
    let second_client = bench
        .client(&bench.start(second).await, "claude-code", &[])
        .await;
    let refused = call(
        &second_client,
        "threads_start",
        json!({"arguments": {"task": TASK}}),
    )
    .await;
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("children_per_day")),
        "{refused}"
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn schedule_changes_require_approval() {
    let bench = Bench::held().await;
    let main = bench.assistant(ThreadId::MAIN).await;
    let token = bench.start(ThreadId::MAIN).await;
    let client = bench.client(&token, "thread", &[]).await;
    let list = || call(&client, "schedules_list", json!({"arguments": {}}));
    let proposal = json!({
        "title": "Bilan",
        "rule": "0 9 3 * *",
        "task": "Use the skill bilan"
    });

    let declined = call_in_background(&client, "schedules_propose", proposal.clone());
    let (id, shown) = next_request(&main, 0).await;
    let card = main.log().since(shown - 1).remove(0).event;
    let Event::Request {
        card: Card::Form { message, .. },
        ..
    } = card
    else {
        panic!("expected an approval form");
    };
    assert!(message.contains("le 3 de chaque mois à 9 h 00"));
    assert!(message.contains("Use the skill bilan"));
    assert_eq!(
        message
            .lines()
            .filter(|line| line.starts_with("03/"))
            .count(),
        3
    );
    assert_eq!(list().await["result"], json!([]));
    bench
        .requests
        .answer(id, Response::Decline, "alix")
        .await
        .unwrap();
    assert_eq!(
        timeout(WAIT, declined).await.unwrap().unwrap()["result"]["status"],
        "declined"
    );
    assert_eq!(list().await["result"], json!([]));

    let proposal = call_in_background(&client, "schedules_propose", proposal);
    let (id, shown) = next_request(&main, shown).await;
    let approve = || Response::Form {
        values: Default::default(),
    };
    bench.requests.answer(id, approve(), "alix").await.unwrap();
    let proposal = timeout(WAIT, proposal).await.unwrap().unwrap();
    let schedule = &proposal["result"]["schedule"];
    assert_eq!(schedule["task"], "Use the skill bilan");
    assert_eq!(schedule["provider"], "claude");
    assert!(schedule["account"].is_null());
    assert_eq!(list().await["result"], json!([schedule]));

    let removal = call_in_background(&client, "schedules_remove", json!({"id": schedule["id"]}));
    let (id, _) = next_request(&main, shown).await;
    assert_eq!(list().await["result"], json!([schedule]));
    bench.requests.answer(id, approve(), "alix").await.unwrap();
    assert_eq!(
        timeout(WAIT, removal).await.unwrap().unwrap()["result"]["status"],
        "removed"
    );
    assert_eq!(list().await["result"], json!([]));
}

#[tokio::test]
async fn command_line_manages_schedules() {
    let bench = Bench::held().await;
    let main = bench.assistant(ThreadId::MAIN).await;
    let token = bench.start(ThreadId::MAIN).await;
    let run = |arguments: &[&str]| {
        let mut command = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
        command
            .arg("schedule")
            .args(arguments)
            .env("FRONDE_URL", format!("http://{}", bench.addr))
            .env("FRONDE_HUB_TOKEN", &token)
            .env_remove("FRONDE_LOG")
            .kill_on_drop(true);
        tokio::spawn(async move {
            let output = timeout(WAIT, command.output()).await.unwrap().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        })
    };
    let approve = || Response::Form {
        values: Default::default(),
    };

    let proposed = run(&[
        "propose",
        "--title",
        "Bilan",
        "--rule",
        "0 9 1 * *",
        "--task",
        "Use the skill bilan",
    ]);
    let (id, shown) = next_request(&main, 0).await;
    bench.requests.answer(id, approve(), "alix").await.unwrap();
    let schedule = proposed.await.unwrap()["schedule"].clone();
    assert_eq!(schedule["rule"], "0 9 1 * *");
    assert_eq!(run(&["ls"]).await.unwrap(), json!([schedule]));

    let removed = run(&["remove", &schedule["id"].to_string()]);
    let (id, shown) = next_request(&main, shown).await;
    let Event::Request {
        card: Card::Form { message, .. },
        ..
    } = main.log().since(shown - 1).remove(0).event
    else {
        panic!("expected a removal form");
    };
    assert!(
        message.contains("le 1er de chaque mois à 9 h 00"),
        "{message}"
    );
    bench.requests.answer(id, approve(), "alix").await.unwrap();
    assert_eq!(removed.await.unwrap()["status"], "removed");
    assert_eq!(run(&["ls"]).await.unwrap(), json!([]));
    bench.gate.notify_waiters();
}

// Thread states: `threads_organize`, and what makes a thread active again.

/// Calls `threads_organize` with `arguments`.
async fn organize(client: &Client, arguments: Value) -> Value {
    call(client, "threads_organize", json!({"arguments": arguments})).await
}

/// What `threads_organize` answers for `action` on `thread`.
fn organized(thread: ThreadId, action: &str, applies: &str) -> Value {
    json!({"thread": thread.0, "action": action, "applies": applies})
}

/// A snooze's end, `hours` from now.
fn in_hours(hours: i64) -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now() + chrono::TimeDelta::hours(hours)
}

/// Whether thread `id` is (snoozed, settled).
async fn put_aside(bench: &Bench, id: ThreadId) -> (bool, bool) {
    let row = bench.threads.get(id).await.unwrap().unwrap();
    (row.snoozed_until.is_some(), row.settled_at.is_some())
}

/// Waits until thread `id` is (snoozed, settled) as `expected`.
async fn until_put_aside(bench: &Bench, id: ThreadId, expected: (bool, bool)) {
    timeout(WAIT, async {
        while put_aside(bench, id).await != expected {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("thread {id} never was {expected:?}"));
}

#[tokio::test]
async fn organize_applies_each_action_to_the_calling_thread() {
    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    let row = || async { bench.threads.get(thread).await.unwrap().unwrap() };
    let until = in_hours(2);

    let pinned = organize(&client, json!({"action": "pin"})).await;
    assert_eq!(
        pinned["result"],
        organized(thread, "pin", "now"),
        "{pinned}"
    );
    assert!(row().await.pinned);
    organize(&client, json!({"action": "unpin"})).await;
    assert!(!row().await.pinned);

    organize(
        &client,
        json!({"action": "snooze", "snoozed_until": until.to_rfc3339()}),
    )
    .await;
    assert_eq!(row().await.snoozed_until, Some(until));
    organize(&client, json!({"action": "unsnooze"})).await;
    assert_eq!(row().await.snoozed_until, None);

    organize(&client, json!({"action": "mark_unread"})).await;
    assert!(row().await.unread_marked_at.is_some());

    // Its own turn runs: the settle waits for its end.
    let settled = organize(&client, json!({"action": "settle"})).await;
    assert_eq!(
        settled["result"],
        organized(thread, "settle", "at_turn_end"),
        "{settled}"
    );
    assert_eq!(put_aside(&bench, thread).await, (false, false));
    bench.gate.notify_waiters();
    until_put_aside(&bench, thread, (false, true)).await;

    let listed = bench.threads.summaries().await.unwrap();
    let summary = listed.iter().find(|summary| summary.id == thread).unwrap();
    assert!(summary.settled && summary.unread);
}

#[tokio::test]
async fn a_later_change_replaces_a_waiting_settle() {
    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    organize(&client, json!({"action": "settle"})).await;
    organize(&client, json!({"action": "unsettle"})).await;
    bench.gate.notify_waiters();
    until_idle(&*bench.assistant(thread).await).await;
    assert_eq!(put_aside(&bench, thread).await, (false, false));
}

#[tokio::test]
async fn organize_refuses_what_it_cannot_do_and_says_how_to_fix_it() {
    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    let past = in_hours(-1).to_rfc3339();
    let far = in_hours(24 * 400).to_rfc3339();
    for (arguments, fix) in [
        (json!({"action": "snooze"}), "snooze needs snoozed_until"),
        (
            json!({"action": "snooze", "snoozed_until": past}),
            "not in the future",
        ),
        (
            json!({"action": "snooze", "snoozed_until": "demain"}),
            "RFC 3339",
        ),
        (
            json!({"action": "snooze", "snoozed_until": far}),
            "365 days",
        ),
        (
            json!({"action": "pin", "snoozed_until": past}),
            "leave it out",
        ),
        (
            json!({"action": "archive"}),
            "only the user archives a thread",
        ),
    ] {
        let refused = organize(&client, arguments.clone()).await;
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|error| error.contains(fix)),
            "{arguments}: {refused}"
        );
    }
    let row = bench.threads.get(thread).await.unwrap().unwrap();
    assert!(row.archived_at.is_none() && row.snoozed_until.is_none());
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn organize_reaches_the_threads_own_sub_agents_only() {
    let bench = held_parent(FakeScript::default()).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    until_idle(&*bench.assistant(child).await).await;

    // The main thread organises its sub-agent, which has no turn: at once.
    let settled = organize(&main, json!({"action": "settle", "thread": child.0})).await;
    assert_eq!(
        settled["result"],
        organized(child, "settle", "now"),
        "{settled}"
    );
    assert_eq!(put_aside(&bench, child).await, (false, true));

    // A sub-agent does not reach its parent.
    let second = bench.new_thread().await;
    let other = bench
        .client(&bench.start(second).await, "claude-code", &[])
        .await;
    for target in [ThreadId::MAIN.0, child.0, 999] {
        let refused = organize(&other, json!({"action": "pin", "thread": target})).await;
        assert_eq!(refused, no_such_thread());
    }

    // An archived sub-agent stays as the owner left it.
    bench.threads.set_archived(child, true).await.unwrap();
    let refused = organize(&main, json!({"action": "pin", "thread": child.0})).await;
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|error| error.contains("only the user brings it back")),
        "{refused}"
    );
    bench.gate.notify_waiters();
}

#[tokio::test]
async fn a_failed_or_stopped_turn_leaves_the_thread_active() {
    let gate = Arc::new(Notify::new());
    let failing = FakeScript {
        fail_prompt: true,
        ..held(&gate)
    };
    let bench = bench(failing).await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    organize(&client, json!({"action": "settle"})).await;
    gate.notify_waiters();
    until_idle(&*bench.assistant(thread).await).await;
    assert_eq!(put_aside(&bench, thread).await, (false, false));

    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    organize(&client, json!({"action": "settle"})).await;
    let assistant = bench.assistant(thread).await;
    assistant.cancel().await;
    bench.gate.notify_waiters();
    until_idle(&assistant).await;
    assert_eq!(put_aside(&bench, thread).await, (false, false));
}

#[tokio::test]
async fn a_card_during_the_turn_leaves_the_thread_active() {
    let bench = Bench::held().await;
    let thread = bench.new_thread().await;
    let client = bench
        .client(&bench.start(thread).await, "claude-code", &[])
        .await;
    let assistant = bench.assistant(thread).await;
    // Snoozed by the owner while it works, and settling at its end by its own call.
    let until = in_hours(1);
    bench
        .threads
        .organize(thread, Organization::Snooze { until })
        .await
        .unwrap();
    organize(&client, json!({"action": "settle"})).await;
    let asked = call_in_background(&client, "user_ask", question());
    let (id, _) = next_request(&assistant, 0).await;
    until_put_aside(&bench, thread, (false, false)).await;

    bench
        .requests
        .answer(id, Response::Decline, "alix")
        .await
        .unwrap();
    timeout(WAIT, asked).await.unwrap().unwrap();
    bench.gate.notify_waiters();
    until_idle(&assistant).await;
    assert_eq!(put_aside(&bench, thread).await, (false, false));
}

#[tokio::test]
async fn a_message_or_the_end_of_its_snooze_makes_a_thread_active() {
    let bench = bench(FakeScript::default()).await;
    let thread = bench.new_thread().await;
    let until = in_hours(1);
    for change in [Organization::Settle, Organization::Snooze { until }] {
        bench.threads.organize(thread, change).await.unwrap();
        assert_ne!(put_aside(&bench, thread).await, (false, false));
        let assistant = bench.assistant(thread).await;
        assistant.send("Salut".into()).await;
        assert_eq!(put_aside(&bench, thread).await, (false, false));
        until_idle(&assistant).await;
    }

    bench
        .threads
        .organize(thread, Organization::Snooze { until })
        .await
        .unwrap();
    let just_before = until - chrono::TimeDelta::seconds(1);
    bench.threads.end_snoozes(just_before).await.unwrap();
    assert_eq!(put_aside(&bench, thread).await, (true, false));
    bench.threads.end_snoozes(until).await.unwrap();
    assert_eq!(put_aside(&bench, thread).await, (false, false));

    let past = Organization::Snooze {
        until: in_hours(-1),
    };
    assert!(bench.threads.organize(thread, past).await.is_err());
}

#[tokio::test]
async fn a_sub_agents_result_makes_its_parent_active() {
    // The result comes once the parent's turn is over.
    let gate = Arc::new(Notify::new());
    let child_gate = Arc::new(Notify::new());
    let bench = bench_with(held(&gate), Some(held(&child_gate)), many()).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let child = start_child(&main, TASK).await;
    token_of(&bench, child).await;
    gate.notify_waiters();
    let assistant = bench.assistant(ThreadId::MAIN).await;
    until_idle(&assistant).await;
    bench
        .threads
        .organize(ThreadId::MAIN, Organization::Settle)
        .await
        .unwrap();
    assert_eq!(put_aside(&bench, ThreadId::MAIN).await, (false, true));
    child_gate.notify_waiters();
    until_put_aside(&bench, ThreadId::MAIN, (false, false)).await;
}

#[tokio::test]
async fn a_queued_result_leaves_the_thread_active() {
    let bench = held_parent(FakeScript::default()).await;
    let main = bench
        .client(&bench.start(ThreadId::MAIN).await, "claude-code", &[])
        .await;
    let assistant = bench.assistant(ThreadId::MAIN).await;
    organize(&main, json!({"action": "settle"})).await;
    start_child(&main, TASK).await;
    // The result waits for the parent's turn to end.
    timeout(WAIT, async {
        while children_ended_in(&assistant).is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the sub-agent never ended");
    // A snooze after it arrived lasts until its wake fires.
    let until = in_hours(1).to_rfc3339();
    organize(&main, json!({"action": "snooze", "snoozed_until": until})).await;
    assert_eq!(put_aside(&bench, ThreadId::MAIN).await, (true, false));
    bench.gate.notify_waiters();
    until_put_aside(&bench, ThreadId::MAIN, (false, false)).await;
}
