use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::{Assistant, Connector, TOPIC, no_account};
use fronde_agent::attachments::{Attachments, Picked};
use fronde_agent::fake::{
    FAKE_MODEL_OPTION, FAKE_MODELS, FAKE_SESSION_ID, FakeHandle, FakeScript, fake_agent, text_chunk,
};
use fronde_agent::log::{ConversationLog, Event, TurnOutcome};
use fronde_agent::threads::{
    Accounts, Binding, Budget, ChildEnd, ChildTask, Delegation, Limits, Pause, StartedBy, ThreadId,
    Threads,
};
use fronde_agent::usage::UsageBook;
use fronde_protocol::usage::{LimitStatus, Window, WindowKind};
use fronde_protocol::{
    Card, ChoiceOption, Field, HoldReason, Outcome, Response, ThreadStatus, ThreadSummary, WokenBy,
};
use fronde_requests::{Ask, Caller, Requests};
use sea_orm::EntityTrait;
use secrecy::ExposeSecret;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

#[path = "threads/review.rs"]
mod review_preference;

const WAIT: Duration = Duration::from_secs(60);
const ARCHIVED: &str = "Cette conversation est archivée : elle ne reçoit plus de message.";
const INTERRUPTED: &str = "La réponse précédente a été interrompue.";
const WAITING: &str = "En attente : d'autres conversations utilisent l'agent.";

fn spec() -> AgentSpec {
    AgentSpec {
        thread: fronde_protocol::ThreadId::MAIN,
        provider: &fronde_agent::provider::Provider::CLAUDE,
        command: vec!["claude-agent-acp".into()],
        env: Vec::new(),
        cwd: "/srv/fronde/agent".into(),
        read_only_workspace: false,
        home: "/srv/fronde/home".into(),
        hub_url: "http://127.0.0.1:7878/mcp".into(),
        hub_token: "hub-token".into(),
        oauth_token: None,
        secret_env: Vec::new(),
        system_prompt: "You are Fronde.".into(),
        usage: None,
        account: Some("claude".into()),
        write: Vec::new(),
        read: Vec::new(),
        held: Default::default(),
    }
}

/// Who the tests answer cards as.
const ALIX: &str = "alix";

/// A connector starting fake agents playing `script`, and their handles.
fn fake_connector(script: FakeScript) -> (Connector, Arc<Mutex<Vec<FakeHandle>>>) {
    let handles = Arc::new(Mutex::new(Vec::new()));
    let connector: Connector = Arc::new({
        let handles = handles.clone();
        move |spec: &AgentSpec, resume, events| {
            let (spec, script, handles) = (spec.clone(), script.clone(), handles.clone());
            Box::pin(async move {
                let (transport, handle) = fake_agent(script);
                handles.lock().unwrap().push(handle);
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    (connector, handles)
}

async fn open(dir: &Path, connector: Connector) -> Arc<Threads> {
    let db = fronde_db::open(dir).await.unwrap();
    Threads::open(db, dir, spec(), connector).await.unwrap()
}

fn events(assistant: &Assistant) -> Vec<Event> {
    assistant
        .log()
        .since(0)
        .into_iter()
        .map(|entry| entry.event)
        .collect()
}

async fn wait_for_turns(assistant: &Assistant, count: usize) -> Vec<Event> {
    timeout(WAIT, async {
        loop {
            let events = events(assistant);
            let ended = events
                .iter()
                .filter(|event| matches!(event, Event::TurnEnded { .. }))
                .count();
            if ended >= count {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the turns did not end")
}

fn user(text: &str) -> Event {
    Event::User {
        text: text.into(),
        by: None,
        attachments: Vec::new(),
    }
}

fn question() -> Card {
    let option = |label: &str| ChoiceOption {
        label: label.into(),
        description: None,
        preview: None,
        recommended: false,
    };
    Card::Form {
        message: String::new(),
        fields: vec![Field::Choice {
            key: "q1".into(),
            header: None,
            question: "Quel agenda ?".into(),
            options: vec![option("Perso"), option("Travail")],
            multi: false,
            other: false,
            required: true,
            note: false,
            default: None,
        }],
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: None,
    }
}

fn ask(topic: &str) -> Ask {
    Ask {
        topic: topic.into(),
        turn: None,
        caller: Caller::Mcp("Codex".into()),
        client_request_id: None,
        card: question(),
        admin_only: false,
        timeout: WAIT,
        tied: false,
        secret_fields: false,
        proposal: None,
    }
}

/// A new database gets thread 1, with the session the agent gives it.
#[tokio::test]
async fn a_new_database_starts_with_the_main_thread() {
    let dir = tempfile::tempdir().unwrap();
    let script = FakeScript {
        updates: vec![text_chunk("Bonjour")],
        ..FakeScript::default()
    };
    let (connector, _) = fake_connector(script);
    let threads = open(dir.path(), connector).await;
    let main = threads.main();
    main.send("Salut".into()).await;
    wait_for_turns(&main, 1).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let row = fronde_entity::threads::Entity::find_by_id(1)
        .one(&db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.session_id.as_deref(), Some(FAKE_SESSION_ID));
}

#[tokio::test]
async fn requests_are_announced_in_their_threads_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let second = threads.create(StartedBy::User, None, "Deux").await.unwrap();
    assert_eq!(second.id, ThreadId(2));
    assert_eq!(second.topic, "thread:2");
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;

    let waiter = requests.ask(ask("thread:2")).await.unwrap();
    let id = waiter.id();
    requests.cancel(id).await.unwrap();

    let thread = threads.assistant(ThreadId(2)).await.unwrap().unwrap();
    let shown = events(&thread);
    assert!(
        matches!(&shown[..], [Event::Request { id: shown, .. }, Event::RequestClosed { id: closed, outcome: Outcome::Cancelled, .. }] if *shown == id && *closed == id),
        "{shown:?}"
    );
    assert!(events(&threads.main()).is_empty());

    // A stream no thread owns shows nothing.
    assert!(requests.ask(ask("thread:9")).await.is_err());
    assert!(events(&threads.main()).is_empty());
}

#[tokio::test]
async fn create_rename_archive_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let parent = threads
        .create(StartedBy::User, None, "Courses")
        .await
        .unwrap();
    let child = threads
        .create(StartedBy::Thread(parent.id), Some(parent.id), "Liste")
        .await
        .unwrap();
    assert_eq!((parent.id, child.id), (ThreadId(2), ThreadId(3)));
    assert_eq!(child.topic, "thread:3");
    assert_eq!(child.parent, Some(parent.id));
    assert_eq!((parent.depth, child.depth), (0, 1));
    assert_eq!(child.started_by, StartedBy::Thread(ThreadId(2)));
    assert_eq!(child.provider, "claude");
    assert!(
        threads
            .create(StartedBy::User, Some(ThreadId(42)), "Orpheline")
            .await
            .is_err()
    );

    threads.rename(child.id, "Liste de courses").await.unwrap();
    threads.set_archived(parent.id, true).await.unwrap();
    assert!(threads.rename(ThreadId(42), "Personne").await.is_err());
    assert!(threads.set_archived(ThreadId::MAIN, true).await.is_err());

    // Kept across a restart.
    drop(threads);
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let live: Vec<_> = threads
        .list(false)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.id, row.title))
        .collect();
    assert_eq!(
        live,
        [
            (ThreadId::MAIN, "Fronde".into()),
            (ThreadId(3), "Liste de courses".to_owned())
        ]
    );
    let all = threads.list(true).await.unwrap();
    assert_eq!(all.len(), 3);
    assert!(all[1].archived_at.is_some());
    let got = threads.get(child.id).await.unwrap().unwrap();
    assert_eq!(got.title, "Liste de courses");
    assert!(got.updated_at >= child.updated_at);
    assert_eq!(threads.get(ThreadId(42)).await.unwrap(), None);
    assert!(threads.assistant(ThreadId(42)).await.unwrap().is_none());

    threads.set_archived(parent.id, false).await.unwrap();
    assert_eq!(threads.list(false).await.unwrap().len(), 3);
    // A new thread never takes an earlier one's id.
    let next = threads
        .create(StartedBy::Mcp("Codex".into()), None, "Quatre")
        .await
        .unwrap();
    assert_eq!(next.id, ThreadId(4));
    assert_eq!(next.started_by, StartedBy::Mcp("Codex".into()));
}

#[tokio::test]
async fn archived_thread_refuses_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, handles) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let row = threads
        .create(StartedBy::User, None, "Vieille")
        .await
        .unwrap();
    let thread = threads.assistant(row.id).await.unwrap().unwrap();
    threads.set_archived(row.id, true).await.unwrap();
    thread.send("Encore là ?".into()).await;
    assert_eq!(
        events(&thread),
        [Event::Notice {
            text: ARCHIVED.into()
        }]
    );

    // Still refused when the thread opens after it was archived.
    drop((threads, thread));
    let (connector, more) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let thread = threads.assistant(row.id).await.unwrap().unwrap();
    thread.send("Et maintenant ?".into()).await;
    assert_eq!(
        events(&thread),
        [
            Event::Notice {
                text: ARCHIVED.into()
            },
            Event::Notice {
                text: ARCHIVED.into()
            }
        ]
    );
    assert!(handles.lock().unwrap().is_empty() && more.lock().unwrap().is_empty());

    // Brought back, it takes messages again.
    threads.set_archived(row.id, false).await.unwrap();
    thread.send("Te revoilà".into()).await;
    let shown = wait_for_turns(&thread, 1).await;
    assert!(shown.contains(&user("Te revoilà")), "{shown:?}");
}

/// A thread other than the main one, stopped in the middle of a turn, is closed at the next start
/// as the main thread is.
#[tokio::test]
async fn open_closes_a_turn_left_open_in_any_thread() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        threads.create(StartedBy::User, None, "Deux").await.unwrap();
        threads
            .create(StartedBy::User, None, "Trois")
            .await
            .unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let log = ConversationLog::open(&db, "thread:2").await.unwrap();
        log.append(user("Un")).await.unwrap();
        log.append(Event::Assistant {
            text: "Je regarde.".into(),
        })
        .await
        .unwrap();
        let log = ConversationLog::open(&db, "thread:3").await.unwrap();
        log.append(user("Un")).await.unwrap();
        log.append(Event::TurnEnded {
            outcome: TurnOutcome::Done,
        })
        .await
        .unwrap();
    }
    let (connector, _) = fake_connector(FakeScript::default());
    let _threads = open(dir.path(), connector).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let read = |topic: &'static str| {
        let db = db.clone();
        async move {
            ConversationLog::open(&db, topic)
                .await
                .unwrap()
                .since(0)
                .into_iter()
                .map(|entry| entry.event)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        read("thread:2").await,
        [
            user("Un"),
            Event::Assistant {
                text: "Je regarde.".into()
            },
            Event::Notice {
                text: INTERRUPTED.into()
            },
            Event::TurnEnded {
                outcome: TurnOutcome::Error
            }
        ]
    );
    assert_eq!(read("thread:3").await.len(), 2);
}

/// Fake agents started for any thread: each records its thread and hub token, and a thread given
/// a gate holds each of its turns after a first chunk until the gate is opened, saying so.
#[derive(Default)]
struct Pooled {
    gates: Mutex<HashMap<ThreadId, Arc<Notify>>>,
    /// A permit each time a turn of a gated thread is held.
    held: Mutex<HashMap<ThreadId, Arc<tokio::sync::Semaphore>>>,
    /// The threads whose agents ask a permission in each turn, after their chunks.
    asking: Mutex<std::collections::HashSet<ThreadId>>,
    /// The requests, kept alive: the threads hold them weakly.
    requests: Mutex<Option<Arc<Requests>>>,
    /// The threads whose agents fail to start.
    failing: Mutex<std::collections::HashSet<ThreadId>>,
    /// Each start: its thread, its hub token and the fake agent's handle.
    started: Mutex<Vec<(ThreadId, String, FakeHandle)>>,
}

impl Pooled {
    fn connector(self: &Arc<Self>) -> Connector {
        let pooled = self.clone();
        Arc::new(move |spec: &AgentSpec, resume, events| {
            let (spec, pooled) = (spec.clone(), pooled.clone());
            Box::pin(async move {
                if pooled.failing.lock().unwrap().contains(&spec.thread) {
                    anyhow::bail!("the agent of thread {} does not start", spec.thread);
                }
                let gate = pooled.gates.lock().unwrap().get(&spec.thread).cloned();
                let held = pooled.held.lock().unwrap().get(&spec.thread).cloned();
                let script = FakeScript {
                    updates: vec![text_chunk("Je regarde."), text_chunk(" : voilà")],
                    pause: gate.map(|gate| (1, gate)),
                    paused: held,
                    ask_permission: pooled.asking.lock().unwrap().contains(&spec.thread),
                    resume: true,
                    ..FakeScript::default()
                };
                let (transport, handle) = fake_agent(script);
                pooled.started.lock().unwrap().push((
                    spec.thread,
                    spec.hub_token.expose_secret().to_owned(),
                    handle,
                ));
                AgentClient::connect(transport, &spec, resume, events).await
            })
        })
    }

    /// Holds thread `id`'s turns until [`Pooled::open`].
    fn gate(&self, id: ThreadId) {
        self.gates
            .lock()
            .unwrap()
            .insert(id, Arc::new(Notify::new()));
        self.held
            .lock()
            .unwrap()
            .insert(id, Arc::new(tokio::sync::Semaphore::new(0)));
    }

    /// Waits until a turn of thread `id`, gated, is held: the next one not waited for yet.
    async fn until_held(&self, id: ThreadId) {
        let held = self.held.lock().unwrap()[&id].clone();
        timeout(WAIT, held.acquire())
            .await
            .unwrap_or_else(|_| panic!("no turn of thread {id} was held"))
            .unwrap()
            .forget();
    }

    /// Lets thread `id`'s running (or next) turn go on.
    fn open(&self, id: ThreadId) {
        self.gates.lock().unwrap()[&id].notify_one();
    }

    /// The threads whose agents started, in order.
    fn threads(&self) -> Vec<ThreadId> {
        self.started
            .lock()
            .unwrap()
            .iter()
            .map(|(thread, ..)| *thread)
            .collect()
    }

    /// The handles of thread `id`'s agents, oldest first.
    fn handles(&self, id: ThreadId) -> Vec<FakeHandle> {
        self.started
            .lock()
            .unwrap()
            .iter()
            .filter(|(thread, ..)| *thread == id)
            .map(|(.., handle)| handle.clone())
            .collect()
    }

    fn token(&self, id: ThreadId) -> String {
        self.started
            .lock()
            .unwrap()
            .iter()
            .rfind(|(thread, ..)| *thread == id)
            .map(|(_, token, _)| token.clone())
            .expect("no agent started for the thread")
    }

    async fn wait_for_starts(&self, count: usize) {
        timeout(WAIT, async {
            while self.started.lock().unwrap().len() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{count} agents never started: {:?}", self.threads()));
    }
}

async fn open_pooled(dir: &Path, max_running: usize) -> (Arc<Threads>, Arc<Pooled>) {
    open_pooled_with(
        dir,
        Budget {
            max_running,
            ..Budget::default()
        },
    )
    .await
}

async fn open_pooled_with(dir: &Path, budget: Budget) -> (Arc<Threads>, Arc<Pooled>) {
    open_pooled_spec(dir, spec(), budget).await
}

async fn open_pooled_spec(
    dir: &Path,
    spec: AgentSpec,
    budget: Budget,
) -> (Arc<Threads>, Arc<Pooled>) {
    let pooled = Arc::new(Pooled::default());
    let db = fronde_db::open(dir).await.unwrap();
    let threads = Threads::open_with(db, dir, spec, pooled.connector(), budget)
        .await
        .unwrap();
    (threads, pooled)
}

async fn new_thread(threads: &Threads, started_by: StartedBy) -> Arc<Assistant> {
    let parent = match started_by {
        StartedBy::Thread(parent) => Some(parent),
        _ => None,
    };
    let row = threads.create(started_by, parent, "Fil").await.unwrap();
    threads.assistant(row.id).await.unwrap().unwrap()
}

async fn wait_until(assistant: &Assistant, what: &str, done: impl Fn(&[Event]) -> bool) {
    timeout(WAIT, async {
        while !done(&events(assistant)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}: {:?}", events(assistant)));
}

fn waiting() -> Event {
    Event::Notice {
        text: WAITING.into(),
    }
}

fn count(events: &[Event], event: &Event) -> usize {
    events.iter().filter(|e| *e == event).count()
}

async fn wait_closed(handle: &FakeHandle) {
    timeout(WAIT, async {
        while !handle.record().closed {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the agent's connection was never closed");
}

async fn wait_for_load(threads: &Threads, expected: (usize, usize, usize)) {
    let mut changes = threads.changes();
    timeout(WAIT, async {
        loop {
            let loads = threads.loads();
            let load = &loads[0].activity;
            if (load.running, load.idle, load.queued) == expected {
                return;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap_or_else(|_| panic!("expected {expected:?}, found {:?}", threads.loads()));
}

/// With two agents at most, a third thread's turn waits, says so once, and starts once one of
/// the running turns ends: that agent, now idle, makes room.
#[tokio::test]
async fn pool_caps_running_agents() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 2).await;
    let main = threads.main();
    let second = new_thread(&threads, StartedBy::User).await;
    let third = new_thread(&threads, StartedBy::User).await;
    for thread in [&main, &second, &third] {
        pooled.gate(thread.thread());
    }

    // Sending starts a turn in the background, so wait for each agent to take its slot in order.
    main.send("Un".into()).await;
    pooled.until_held(main.thread()).await;
    second.send("Deux".into()).await;
    pooled.until_held(second.thread()).await;
    third.send("Trois".into()).await;
    wait_until(&third, "the third turn never said it waits", |events| {
        events.contains(&waiting())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(pooled.threads(), [main.thread(), second.thread()]);
    assert!(!third.agent_running());
    wait_for_load(&threads, (2, 0, 1)).await;

    // The main turn ends: its idle agent stops for the third thread's.
    pooled.open(main.thread());
    wait_for_turns(&main, 1).await;
    pooled.wait_for_starts(3).await;
    assert_eq!(pooled.threads()[2], third.thread());
    wait_closed(&pooled.handles(main.thread())[0]).await;
    assert!(!main.agent_running());
    assert!(second.agent_running());
    wait_for_load(&threads, (2, 0, 0)).await;

    pooled.open(second.thread());
    pooled.open(third.thread());
    let shown = wait_for_turns(&third, 1).await;
    assert_eq!(count(&shown, &waiting()), 1, "{shown:?}");
    assert_eq!(
        shown.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Done
        })
    );
    assert!(
        shown
            .iter()
            .any(|event| matches!(event, Event::Assistant { text } if text.contains("voilà"))),
        "{shown:?}"
    );
    wait_for_turns(&second, 1).await;
    wait_for_load(&threads, (0, 2, 0)).await;
    assert!(second.stop_agent().await);
    wait_for_load(&threads, (0, 1, 0)).await;
    assert!(!events(&main).contains(&waiting()));
    assert!(!events(&second).contains(&waiting()));
}

/// A turn counts as running before its agent connects and leaves the count on timeout.
#[tokio::test]
async fn account_load_covers_connection_start_and_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let connecting = Arc::new(Notify::new());
    let connector: Connector = Arc::new({
        let connecting = connecting.clone();
        move |_, _, _| {
            let connecting = connecting.clone();
            Box::pin(async move {
                connecting.notify_one();
                std::future::pending().await
            })
        }
    });
    let threads = open(dir.path(), connector).await;
    let main = threads.main();

    main.send("Bonjour".into()).await;
    timeout(WAIT, connecting.notified()).await.unwrap();
    assert!(!main.agent_running());
    let load = &threads.loads()[0].activity;
    assert_eq!(load.account, "claude");
    assert_eq!((load.running, load.idle, load.queued), (1, 0, 0));

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
    let shown = wait_for_turns(&main, 1).await;
    assert!(shown.contains(&Event::Notice {
        text: "L'agent ne répond pas au démarrage.".into(),
    }));
    assert_eq!(
        shown.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Error
        })
    );
    wait_for_load(&threads, (0, 0, 0)).await;
}

/// A failed prompt drops the session and leaves neither a running nor an idle count.
#[tokio::test]
async fn account_load_clears_after_a_failed_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let (connector, handles) = fake_connector(FakeScript {
        updates: vec![text_chunk("Je regarde.")],
        pause: Some((0, gate.clone())),
        paused: Some(paused.clone()),
        fail_prompt: true,
        ..FakeScript::default()
    });
    let threads = open(dir.path(), connector).await;
    let main = threads.main();

    main.send("Bonjour".into()).await;
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    assert!(main.agent_running());
    wait_for_load(&threads, (1, 0, 0)).await;

    gate.notify_one();
    assert_eq!(
        wait_for_turns(&main, 1).await.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Error
        })
    );
    let handle = handles.lock().unwrap()[0].clone();
    wait_closed(&handle).await;
    assert!(!main.agent_running());
    wait_for_load(&threads, (0, 0, 0)).await;
}

/// An idle agent that exits on its own leaves the idle count.
#[tokio::test]
async fn account_load_clears_after_an_idle_agent_exits() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 1).await;
    let main = threads.main();

    main.send("Bonjour".into()).await;
    wait_for_turns(&main, 1).await;
    wait_for_load(&threads, (0, 1, 0)).await;
    pooled.handles(main.thread())[0].exit();
    wait_for_load(&threads, (0, 0, 0)).await;
    assert!(!main.agent_running());
}

/// Two idle agents and a third thread's turn: the agent idle for longer stops, the other stays.
#[tokio::test]
async fn lru_idle_agent_makes_room() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 2).await;
    let main = threads.main();
    let second = new_thread(&threads, StartedBy::User).await;
    let third = new_thread(&threads, StartedBy::User).await;

    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    second.send("Deux".into()).await;
    wait_for_turns(&second, 1).await;
    assert!(main.agent_running() && second.agent_running());

    third.send("Trois".into()).await;
    let shown = wait_for_turns(&third, 1).await;
    // Room was made at once: no wait to tell.
    assert!(!shown.contains(&waiting()), "{shown:?}");
    wait_closed(&pooled.handles(main.thread())[0]).await;
    assert!(!main.agent_running());
    assert!(second.agent_running() && third.agent_running());
    assert!(!pooled.handles(second.thread())[0].record().closed);
    // The stopped agent's token is revoked; the others' still work.
    let token = pooled.token(main.thread());
    assert!(threads.holder(token.as_bytes()).await.is_none());
    let token = pooled.token(second.thread());
    assert!(threads.holder(token.as_bytes()).await.is_some());
}

/// With two agents at most, the threads you did not start share one: two children queue behind
/// a running one, and a message to the main thread starts at once.
#[tokio::test]
async fn children_never_take_the_last_slot() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 2).await;
    let main = threads.main();
    let parent = StartedBy::Thread(ThreadId::MAIN);
    let first = new_thread(&threads, parent.clone()).await;
    let second = new_thread(&threads, parent.clone()).await;
    let third = new_thread(&threads, parent).await;
    for child in [&first, &second, &third] {
        pooled.gate(child.thread());
    }

    first.send("Un".into()).await;
    pooled.wait_for_starts(1).await;
    second.send("Deux".into()).await;
    third.send("Trois".into()).await;
    for child in [&second, &third] {
        wait_until(child, "a child never said it waits", |events| {
            events.contains(&waiting())
        })
        .await;
    }

    main.send("Bonjour".into()).await;
    let shown = wait_for_turns(&main, 1).await;
    assert!(!shown.contains(&waiting()), "{shown:?}");
    assert_eq!(
        shown.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Done
        })
    );
    assert_eq!(pooled.threads(), [first.thread(), main.thread()]);

    // Stop gives up a wait.
    wait_for_load(&threads, (1, 1, 2)).await;
    third.cancel().await;
    assert_eq!(
        wait_for_turns(&third, 1).await.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Cancelled
        })
    );

    until_done(&third).await;
    assert_eq!(threads.loads()[0].activity.queued, 1);

    // Once the first child's turn ends, the second's starts in its place.
    pooled.open(first.thread());
    pooled.open(second.thread());
    let shown = wait_for_turns(&second, 1).await;
    assert_eq!(count(&shown, &waiting()), 1, "{shown:?}");
    assert_eq!(
        pooled.threads(),
        [first.thread(), main.thread(), second.thread()]
    );
    wait_closed(&pooled.handles(first.thread())[0]).await;
    // The main thread's idle agent was not the one stopped: a child's makes room for a child.
    assert!(main.agent_running());
}

/// A sub-agent waits for a slot rather than stop the idle agent of a thread you started; your
/// next message stops one.
#[tokio::test]
async fn children_never_stop_your_idle_agents() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 2).await;
    let main = threads.main();
    let other = new_thread(&threads, StartedBy::User).await;
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    other.send("Deux".into()).await;
    wait_for_turns(&other, 1).await;

    let child = new_thread(&threads, StartedBy::Thread(ThreadId::MAIN)).await;
    child.send("Trois".into()).await;
    wait_until(&child, "the child never said it waits", |events| {
        events.contains(&waiting())
    })
    .await;
    assert!(main.agent_running() && other.agent_running());

    let third = new_thread(&threads, StartedBy::User).await;
    third.send("Quatre".into()).await;
    wait_for_turns(&third, 1).await;
    wait_for_turns(&child, 1).await;
    assert_eq!(pooled.threads().len(), 4);
}

/// A thread on a provider without an account starts no agent and says why, and starts no
/// sub-agent.
#[tokio::test]
async fn a_provider_without_an_account_starts_no_agent() {
    let dir = tempfile::tempdir().unwrap();
    let spec = AgentSpec {
        account: None,
        ..spec()
    };
    let (threads, pooled) = open_pooled_spec(dir.path(), spec, Budget::default()).await;
    let main = threads.main();

    main.send("Bonjour".into()).await;
    let shown = wait_for_turns(&main, 1).await;
    assert!(
        shown.contains(&Event::Notice {
            text: no_account(&fronde_agent::provider::Provider::CLAUDE)
        }),
        "{shown:?}"
    );
    assert_eq!(
        shown.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Error
        })
    );
    let error = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                task: "Mesure la porte".into(),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<Delegation>(),
        Some(&Delegation::NoAccount {
            provider: "claude".into()
        })
    );
    assert!(pooled.threads().is_empty());
}

/// An agent idle for `idle_stop` stops, its token revoked; the next message starts it again and
/// resumes the same session.
#[tokio::test]
async fn idle_agent_stops_and_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 3).await;
    let main = threads.main();
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    let token = pooled.token(main.thread());
    assert!(threads.holder(token.as_bytes()).await.is_some());

    // Paused only while nothing is written, as in the assistant's tests: the database is written
    // by a thread of its own, which a paused clock does not wait for.
    tokio::time::pause();
    tokio::time::sleep(Budget::default().idle_stop - Duration::from_secs(1)).await;
    assert!(main.agent_running());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!main.agent_running());
    tokio::time::resume();
    wait_closed(&pooled.handles(main.thread())[0]).await;
    assert!(threads.holder(token.as_bytes()).await.is_none());

    main.send("Deux".into()).await;
    let shown = wait_for_turns(&main, 2).await;
    let handles = pooled.handles(main.thread());
    assert_eq!(handles.len(), 2);
    let record = handles[1].record();
    assert!(record.new_sessions.is_empty(), "{record:?}");
    assert_eq!(record.resumes.len(), 1);
    assert_eq!(record.resumes[0].session_id.0.as_ref(), FAKE_SESSION_ID);
    assert_eq!(count(&shown, &user("Deux")), 1);
    assert!(
        !shown
            .iter()
            .any(|event| matches!(event, Event::Notice { .. })),
        "{shown:?}"
    );

    // A new turn before the delay keeps the agent: the delay starts over at its end.
    tokio::time::pause();
    tokio::time::sleep(Budget::default().idle_stop - Duration::from_secs(1)).await;
    assert!(main.agent_running());
    tokio::time::resume();
    main.send("Trois".into()).await;
    wait_for_turns(&main, 3).await;
    tokio::time::pause();
    tokio::time::sleep(Budget::default().idle_stop - Duration::from_secs(1)).await;
    assert!(main.agent_running());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!main.agent_running());
    tokio::time::resume();
    assert_eq!(pooled.handles(main.thread()).len(), 2);
}

#[tokio::test]
async fn ordinary_threads_skip_leftover_checkouts_even_without_git_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let files = [
        "threads/2/work/checkout/story",
        "threads/3/work/renamed/notes",
    ]
    .map(|path| dir.path().join(path));
    for file in &files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "keep me").unwrap();
    }
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let row = threads.create(StartedBy::User, None, "Next").await.unwrap();
    assert_eq!(row.id, ThreadId(4));
    for id in [2, 3] {
        assert!(threads.get(ThreadId(id)).await.unwrap().is_none());
    }
    for file in files {
        assert_eq!(std::fs::read_to_string(file).unwrap(), "keep me");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn ordinary_threads_skip_leftover_dangling_work_links() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("threads/2/work");
    std::fs::create_dir_all(work.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink("missing", &work).unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let row = threads.create(StartedBy::User, None, "Next").await.unwrap();
    assert_eq!(row.id, ThreadId(3));
    assert!(work.is_symlink());
}

/// A thread's directory left from an earlier database (restored from a backup, or made anew)
/// is moved aside before a new thread takes its id: the new agent never finds the old one's
/// files.
#[tokio::test]
async fn a_new_thread_never_inherits_an_earlier_threads_files() {
    let dir = tempfile::tempdir().unwrap();
    let leftover = dir.path().join("threads/2/home/.claude/projects/old.jsonl");
    std::fs::create_dir_all(leftover.parent().unwrap()).unwrap();
    std::fs::write(&leftover, "an earlier conversation").unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;

    let row = threads
        .create(StartedBy::User, None, "Nouveau")
        .await
        .unwrap();
    assert_eq!(row.id, ThreadId(2));
    assert!(!dir.path().join("threads/2").exists());
    let aside: Vec<_> = std::fs::read_dir(dir.path().join("threads"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert!(aside[0].starts_with("2.old-"), "{aside:?}");
    let kept = dir
        .path()
        .join("threads")
        .join(&aside[0])
        .join("home/.claude/projects/old.jsonl");
    assert_eq!(
        std::fs::read_to_string(kept).unwrap(),
        "an earlier conversation"
    );

    // Its agent starts in fresh directories.
    let thread = threads.assistant(row.id).await.unwrap().unwrap();
    thread.send("Salut".into()).await;
    wait_for_turns(&thread, 1).await;
    assert!(dir.path().join("threads/2/work").is_dir());
    assert!(!dir.path().join("threads/2/home/.claude").exists());
    // A thread whose directory is not there takes its id as usual.
    let next = threads
        .create(StartedBy::User, None, "Encore")
        .await
        .unwrap();
    assert_eq!(next.id, ThreadId(3));
}

/// The thread's model is chosen through the session's config options after each open or
/// resume, since a resumed session may come back on the agent's default; the models seen are
/// kept for choosing one before an agent runs.
#[tokio::test]
async fn model_is_applied_again_after_resume() {
    let dir = tempfile::tempdir().unwrap();
    let script = FakeScript {
        resume: true,
        models: true,
        ..FakeScript::default()
    };
    let (connector, started) = fake_connector(script);
    let threads = open(dir.path(), connector).await;
    assert!(threads.models("claude").await.unwrap().is_empty());
    threads
        .set_model(ThreadId::MAIN, Some("fake-large"))
        .await
        .unwrap();
    assert_eq!(
        threads
            .get(ThreadId::MAIN)
            .await
            .unwrap()
            .unwrap()
            .model
            .as_deref(),
        Some("fake-large")
    );
    let main = threads.main();
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    assert!(main.stop_agent().await);
    main.send("Deux".into()).await;
    wait_for_turns(&main, 2).await;

    let handles = started.lock().unwrap().clone();
    assert_eq!(handles.len(), 2);
    let chosen = [(FAKE_MODEL_OPTION.to_owned(), "fake-large".to_owned())];
    let first = handles[0].record();
    assert_eq!(first.new_sessions.len(), 1);
    assert_eq!(first.config_sets, chosen);
    let second = handles[1].record();
    assert!(second.new_sessions.is_empty(), "{second:?}");
    assert_eq!(second.resumes.len(), 1);
    assert_eq!(second.config_sets, chosen);
    let models: Vec<String> = threads
        .models("claude")
        .await
        .unwrap()
        .into_iter()
        .map(|model| model.id)
        .collect();
    assert_eq!(models, FAKE_MODELS);

    // Back to the agent's default: nothing is asked of the next session.
    threads.set_model(ThreadId::MAIN, None).await.unwrap();
    assert!(main.stop_agent().await);
    main.send("Trois".into()).await;
    wait_for_turns(&main, 3).await;
    let third = started.lock().unwrap()[2].record();
    assert!(third.config_sets.is_empty(), "{third:?}");
}

/// A notice can advance an idle chat after the page read its cursor. Only an explicit
/// retry on the new cursor may claim the upload and start a turn.
#[tokio::test]
async fn stale_plain_send_leaves_the_upload_for_an_explicit_retry() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 1).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let main = threads.main();
    let log = main.log();
    let after = log.last_seq();
    let body = futures::stream::iter([Ok::<_, std::io::Error>(b"document")]);
    let file = threads
        .attachments()
        .upload(ALIX, "note.txt", 100, body)
        .await
        .unwrap();
    let picked = Picked {
        owner: ALIX.into(),
        ids: vec![file.id.clone()],
    };
    let send = |cursor| {
        threads.send_with_receipt(
            main.thread(),
            log.log_id(),
            cursor,
            "Read this".into(),
            picked.clone(),
        )
    };
    let notice = log
        .append(Event::Notice { text: "new".into() })
        .await
        .unwrap();
    assert_eq!(notice.seq, after + 1);
    let refused = send(after).await.unwrap_err();
    assert_eq!(
        refused.downcast_ref(),
        Some(&fronde_agent::threads::Refusal::NotRecorded)
    );
    assert_eq!(log.since(after), [notice]);
    assert_eq!(main.status(), ThreadStatus::Idle);
    assert_eq!(main.current_turn().await, None);
    assert!(pooled.threads().is_empty());
    assert_eq!(
        Attachments::check(&db, &picked).await.unwrap(),
        std::slice::from_ref(&file)
    );

    let receipt = send(after + 1).await.unwrap();
    assert_eq!(receipt, after + 2);
    wait_for_turns(&main, 1).await;
    let users: Vec<_> = log
        .since(after)
        .into_iter()
        .filter(|entry| matches!(entry.event, Event::User { .. }))
        .map(|entry| (entry.seq, entry.event))
        .collect();
    assert_eq!(
        users,
        [(
            receipt,
            Event::User {
                text: "Read this".into(),
                by: None,
                attachments: vec![file],
            }
        )]
    );
    let given = prompts(&pooled, main.thread());
    assert_eq!(given.len(), 1);
    assert!(given[0].starts_with("Read this") && given[0].contains("note.txt"));
}

#[tokio::test]
async fn model_send_overrides_a_retired_model_on_resume_only_for_owner_chats() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, started) = fake_connector(FakeScript {
        resume: true,
        models: true,
        ..FakeScript::default()
    });
    let threads = open(dir.path(), connector).await;
    let id = ThreadId::MAIN;
    let main = threads.main();
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    assert!(main.stop_agent().await);
    threads.set_model(id, Some("retired")).await.unwrap();
    let account = threads.account(&threads.existing(id).await.unwrap());
    for (starter, parent) in [
        (StartedBy::Thread(id), Some(id)),
        (StartedBy::Mcp("external".into()), None),
        (StartedBy::Schedule(1), None),
    ] {
        let row = threads.create(starter, parent, "Autre").await.unwrap();
        assert!(!summary_of(&threads.summaries().await.unwrap(), row.id).can_choose_model);
        let refused = threads
            .send_on_model(
                row.id,
                "claude",
                "fake-large".into(),
                "Non".into(),
                Default::default(),
            )
            .await
            .unwrap_err();
        assert_eq!(
            refused.downcast_ref(),
            Some(&fronde_agent::threads::Refusal::FixedModel)
        );
    }
    threads
        .send_on_model(
            id,
            "claude",
            "fake-large".into(),
            "Deux".into(),
            Default::default(),
        )
        .await
        .unwrap();
    wait_for_turns(&main, 2).await;
    assert!(main.stop_agent().await);
    main.send("Trois".into()).await;
    wait_for_turns(&main, 3).await;
    let row = threads.existing(id).await.unwrap();
    assert_eq!(row.model.as_deref(), Some("fake-large"));
    assert_eq!(threads.account(&row), account);
    let handles = started.lock().unwrap();
    assert_eq!(handles.len(), 3);
    for (handle, text) in handles[1..].iter().zip(["Deux", "Trois"]) {
        let record = handle.record();
        assert_eq!(record.resumes.len(), 1);
        assert!(record.new_sessions.is_empty());
        assert_eq!(
            record.config_sets,
            [(FAKE_MODEL_OPTION.into(), "fake-large".into())]
        );
        assert_eq!(record.prompts, [text]);
    }
}

#[tokio::test]
async fn model_resume_restores_the_implicit_model_after_an_uncertain_switch() {
    let dir = tempfile::tempdir().unwrap();
    let saved_model = Arc::new(Mutex::new("fake-small".to_owned()));
    let (connector, started) = fake_connector(FakeScript {
        resume: true,
        models: true,
        saved_model: Some(saved_model.clone()),
        interrupt_model: Some("fake-large"),
        ..FakeScript::default()
    });
    let id = ThreadId::MAIN;
    let threads = open(dir.path(), connector.clone()).await;
    let main = threads.main();
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    assert_eq!(threads.existing(id).await.unwrap().model, None);
    threads
        .send_on_model(
            id,
            "claude",
            "fake-large".into(),
            "Pas transmis".into(),
            Default::default(),
        )
        .await
        .unwrap();
    timeout(WAIT, async {
        while started.lock().unwrap()[0].record().config_sets.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(*saved_model.lock().unwrap(), "fake-large");
    main.cancel().await;
    wait_for_turns(&main, 2).await;
    assert_eq!(started.lock().unwrap()[0].record().prompts, ["Un"]);
    drop(main);
    drop(threads);
    let reopened = open(dir.path(), connector).await;
    let main = reopened.main();
    main.send("Deux".into()).await;
    wait_for_turns(&main, 3).await;
    let second = started.lock().unwrap()[1].record();
    assert_eq!(second.resumes.len(), 1);
    assert!(second.new_sessions.is_empty());
    assert_eq!(second.prompts, ["Deux"]);
    assert_eq!(second.prompt_models, ["fake-small"]);
}

/// A model the agent does not offer fails the turn's start before any prompt reaches it.
#[tokio::test]
async fn unknown_thread_model_fails_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let script = FakeScript {
        models: true,
        ..FakeScript::default()
    };
    let (connector, handles) = fake_connector(script);
    let threads = open(dir.path(), connector).await;
    threads
        .set_model(ThreadId::MAIN, Some("fake-huge"))
        .await
        .unwrap();
    let main = threads.main();
    main.send("Un".into()).await;
    let shown = wait_for_turns(&main, 1).await;
    assert!(
        shown.contains(&Event::Notice {
            text: "L'agent a rencontré une erreur.".into()
        }),
        "{shown:?}"
    );
    let record = handles.lock().unwrap()[0].record();
    assert!(record.config_sets.is_empty(), "{record:?}");
    assert!(!main.agent_running());
}

/// A thread that names no model runs on its account's, at each start of its agent, and its own
/// model wins. An account's model that the agent does not offer fails the start, naming it.
#[tokio::test]
async fn a_thread_without_a_model_runs_on_its_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let script = FakeScript {
        resume: true,
        models: true,
        ..FakeScript::default()
    };
    let (connector, started) = fake_connector(script);
    let open = async |model: &str| {
        let mut accounts = Accounts::default();
        accounts.insert(binding("claude", "claude"));
        accounts.set_account_model("claude", model);
        let db = fronde_db::open(dir.path()).await.unwrap();
        let spec = spec();
        Threads::open_accounts(
            db,
            dir.path(),
            spec,
            connector.clone(),
            accounts,
            Budget::default(),
        )
        .await
        .unwrap()
    };
    let threads = open("fake-review").await;
    let main = threads.main();
    main.send("Un".into()).await;
    wait_for_turns(&main, 1).await;
    // The account's model is not kept on the thread.
    let row = threads.get(ThreadId::MAIN).await.unwrap().unwrap();
    assert_eq!(row.model, None);

    threads
        .set_model(ThreadId::MAIN, Some("fake-large"))
        .await
        .unwrap();
    assert!(main.stop_agent().await);
    main.send("Deux".into()).await;
    wait_for_turns(&main, 2).await;

    threads.set_model(ThreadId::MAIN, None).await.unwrap();
    assert!(main.stop_agent().await);
    main.send("Trois".into()).await;
    wait_for_turns(&main, 3).await;

    let sets: Vec<Vec<(String, String)>> = started
        .lock()
        .unwrap()
        .iter()
        .map(|handle| handle.record().config_sets)
        .collect();
    let set = |model: &str| vec![(FAKE_MODEL_OPTION.to_owned(), model.to_owned())];
    assert_eq!(
        sets,
        [set("fake-review"), set("fake-large"), set("fake-review")]
    );
    assert!(main.stop_agent().await);
    drop((main, threads));

    let threads = open("fake-huge").await;
    let main = threads.main();
    main.send("Quatre".into()).await;
    let shown = wait_for_turns(&main, 4).await;
    assert!(
        shown.iter().any(|event| matches!(
            event,
            Event::Notice { text } if text.contains("« fake-huge » du compte Claude « claude »")
        )),
        "{shown:?}"
    );
    assert!(!main.agent_running());
}

/// A thread stored for a provider that is not configured does not open.
#[tokio::test]
async fn a_thread_of_another_provider_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let row = threads
        .create(StartedBy::User, None, "Ailleurs")
        .await
        .unwrap();
    assert_eq!(row.provider, "claude");
    use sea_orm::QueryFilter;
    let db = fronde_db::open(dir.path()).await.unwrap();
    fronde_entity::threads::Entity::update_many()
        .col_expr(
            fronde_entity::threads::Column::Provider,
            sea_orm::sea_query::Expr::value("codex"),
        )
        .filter(sea_orm::ColumnTrait::eq(
            &fronde_entity::threads::Column::Id,
            row.id.0,
        ))
        .exec(&db)
        .await
        .unwrap();
    let Err(error) = threads.assistant(row.id).await else {
        panic!("the thread opened");
    };
    let error = error.to_string();
    assert!(
        error.contains("\"codex\", which is not configured"),
        "{error}"
    );
}

fn summary_of(list: &[ThreadSummary], id: ThreadId) -> &ThreadSummary {
    list.iter()
        .find(|thread| thread.id == id)
        .unwrap_or_else(|| panic!("thread {id} is not listed: {list:?}"))
}

/// A thread made from the chat is titled after its first message; the same `client_id` again
/// (a retry) gets the same thread.
#[tokio::test]
async fn create_from_chat_titles_and_retries() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let changes = threads.changes();
    let (row, fresh) = threads
        .create_from_chat(
            "c1",
            "Range\nle garage\u{202E} demain",
            None,
            None,
            &Default::default(),
        )
        .await
        .unwrap();
    assert!(fresh);
    assert_eq!(row.title, "Range le garage demain");
    assert_eq!(row.started_by, StartedBy::User);
    assert!(changes.has_changed().unwrap());

    let (again, fresh) = threads
        .create_from_chat("c1", "Range le garage", None, None, &Default::default())
        .await
        .unwrap();
    assert!(!fresh);
    assert_eq!(again.id, row.id);
    let assistant = threads.assistant(row.id).await.unwrap().unwrap();
    let log = wait_for_turns(&assistant, 1).await;
    assert_eq!(
        log.iter()
            .filter(|event| matches!(event, Event::User { .. }))
            .collect::<Vec<_>>(),
        [&user("Range\nle garage\u{202E} demain")],
    );
    // Once archived, the id may start a new thread.
    threads.set_archived(row.id, true).await.unwrap();
    let (other, fresh) = threads
        .create_from_chat("c1", "Encore", None, None, &Default::default())
        .await
        .unwrap();
    assert!(fresh);
    assert_ne!(other.id, row.id);
    assert_eq!(threads.list(true).await.unwrap().len(), 3);
}

#[tokio::test]
async fn create_from_chat_does_not_need_sql_again_to_start_the_committed_turn() {
    use sea_orm::{SqlxSqliteConnector, sqlx};
    use std::sync::atomic::{AtomicBool, Ordering};

    let dir = tempfile::tempdir().unwrap();
    fronde_db::open(dir.path())
        .await
        .unwrap()
        .close()
        .await
        .unwrap();
    let armed = Arc::new(AtomicBool::new(false));
    let committed = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .after_release({
            let (armed, committed, release) = (armed.clone(), committed.clone(), release.clone());
            move |conn, _| {
                let (armed, committed, release) =
                    (armed.clone(), committed.clone(), release.clone());
                Box::pin(async move {
                    if armed.load(Ordering::Acquire)
                        && sqlx::query_scalar::<_, bool>(
                            "SELECT EXISTS(SELECT 1 FROM stream_entries WHERE topic = 'thread:2')",
                        )
                        .fetch_one(conn)
                        .await?
                    {
                        armed.store(false, Ordering::Release);
                        committed.notify_one();
                        release.notified().await;
                    }
                    Ok(true)
                })
            }
        })
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(fronde_db::path(dir.path())),
        )
        .await
        .unwrap();
    let db = SqlxSqliteConnector::from_sqlx_sqlite_pool(pool);
    let (connector, handles) = fake_connector(FakeScript::default());
    let threads = Threads::open(db.clone(), dir.path(), spec(), connector)
        .await
        .unwrap();
    armed.store(true, Ordering::Release);
    // Hold the only connection as soon as the first entry commits. Any attempt to reopen the
    // stream from SQLite before confirming the creation would fail to acquire a connection.
    let created = timeout(
        WAIT,
        threads.create_from_chat("c1", "Premier message", None, None, &Default::default()),
    )
    .await;
    release.notify_one();
    let (row, fresh) = created
        .unwrap()
        .expect("the committed thread must be confirmed");
    assert!(fresh);
    timeout(WAIT, committed.notified()).await.unwrap();
    let assistant = threads.assistant(row.id).await.unwrap().unwrap();
    let events = wait_for_turns(&assistant, 1).await;
    assert_eq!(events[0], user("Premier message"));
    assert_eq!(handles.lock().unwrap()[0].record().prompts.len(), 1);

    let reopened = ConversationLog::open(&db, &row.topic).await.unwrap();
    assert_eq!(reopened.log_id(), assistant.log().log_id());
    assert_eq!(reopened.since(0), assistant.log().since(0));
}

/// A thread made from the chat runs on the provider and model asked: a provider that runs no
/// background turn too, since the owner starts its turns. A provider that is not configured or
/// has no account, and a model that the provider's agent does not offer, are refused.
#[tokio::test]
async fn create_from_chat_takes_a_provider_and_model() {
    use fronde_agent::provider::Provider;

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let mut accounts = Accounts::default();
    for provider in [&Provider::CLAUDE, &Provider::CODEX, &Provider::AGY] {
        accounts.add_provider(provider, vec![provider.id.to_owned()]);
    }
    accounts.insert(binding("claude", Provider::CLAUDE.id));
    accounts.insert(binding("google", Provider::AGY.id));
    let (connector, _) = fake_connector(FakeScript {
        models: true,
        ..FakeScript::default()
    });
    let threads = Threads::open_accounts(
        database,
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();

    // Codex has no account: not offered. The base provider comes first.
    let choices = threads.choices().await.unwrap();
    let offered: Vec<_> = choices
        .iter()
        .map(|choice| (choice.id.as_str(), choice.name.as_str()))
        .collect();
    assert_eq!(offered, [("claude", "Claude"), ("agy", "Antigravity")]);
    assert!(choices.iter().all(|choice| choice.models.is_empty()));

    let refused = async |provider, model| {
        threads
            .create_from_chat("c1", "Salut", provider, model, &Default::default())
            .await
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused(Some("gemini"), None).await,
        "Ce fournisseur n'est pas configuré : choisis-en un dans la liste."
    );
    assert!(
        refused(Some("codex"), None)
            .await
            .starts_with("Aucun abonnement Codex n'est configuré")
    );
    assert!(
        refused(None, Some(FAKE_MODELS[1]))
            .await
            .starts_with("Les modèles de Claude ne sont connus qu'après")
    );
    assert_eq!(threads.list(true).await.unwrap().len(), 1);

    let (row, _) = threads
        .create_from_chat("c1", "Salut", Some("agy"), None, &Default::default())
        .await
        .unwrap();
    assert_eq!((row.provider.as_str(), row.model), ("agy", None));
    // A retry gets the thread made, whatever it asks.
    let (again, fresh) = threads
        .create_from_chat("c1", "Salut", Some("gemini"), None, &Default::default())
        .await
        .unwrap();
    assert_eq!((again.id, fresh), (row.id, false));

    // The agent's first start tells which models it offers.
    let assistant = threads.main();
    assistant.send("Bonjour".into()).await;
    wait_for_turns(&assistant, 1).await;
    let choices = threads.choices().await.unwrap();
    assert_eq!(choices[0].models.len(), FAKE_MODELS.len());
    assert!(
        threads
            .create_from_chat(
                "c2",
                "Salut",
                Some("claude"),
                Some("fake-huge"),
                &Default::default()
            )
            .await
            .unwrap_err()
            .to_string()
            .starts_with("Claude ne propose pas ce modèle")
    );
    let (row, fresh) = threads
        .create_from_chat(
            "c2",
            "Salut",
            Some("claude"),
            Some(FAKE_MODELS[1]),
            &Default::default(),
        )
        .await
        .unwrap();
    assert!(fresh);
    assert_eq!(row.provider, "claude");
    assert_eq!(row.model.as_deref(), Some(FAKE_MODELS[1]));
    // The first turn can already have started a session and advanced the activity time.
    let mut stored = threads.get(row.id).await.unwrap().unwrap();
    assert!(stored.updated_at >= row.updated_at);
    stored.updated_at = row.updated_at;
    assert_eq!(stored, row);
    let list = threads.summaries().await.unwrap();
    let summary = summary_of(&list, row.id);
    assert_eq!(summary.provider, "claude");
    assert_eq!(summary.model.as_deref(), Some(FAKE_MODELS[1]));
}

/// The thread list shows each thread's status live (queued, running, how its last turn ended),
/// its open cards, and its last activity; each change is told.
#[tokio::test]
async fn summaries_show_status_cards_and_activity() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_pooled(dir.path(), 1).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let main = threads.main();
    let second = new_thread(&threads, StartedBy::User).await;
    let created = threads.get(second.thread()).await.unwrap().unwrap();
    let list = threads.summaries().await.unwrap();
    assert_eq!(summary_of(&list, ThreadId::MAIN).status, ThreadStatus::Idle);
    assert_eq!(
        summary_of(&list, second.thread()).updated_at,
        created.updated_at
    );

    let mut changes = threads.changes();
    pooled.gate(main.thread());
    pooled.gate(second.thread());
    main.send("Un".into()).await;
    assert!(changes.has_changed().unwrap());
    pooled.wait_for_starts(1).await;
    second.send("Deux".into()).await;
    wait_until(&second, "the second turn never said it waits", |events| {
        events.contains(&waiting())
    })
    .await;
    let list = threads.summaries().await.unwrap();
    assert_eq!(
        summary_of(&list, ThreadId::MAIN).status,
        ThreadStatus::Running
    );
    assert_eq!(
        summary_of(&list, second.thread()).status,
        ThreadStatus::Queued
    );
    let last = second.log().since(0).last().unwrap().at;
    assert_eq!(summary_of(&list, second.thread()).updated_at, last);

    // A card in the second thread: its badge.
    changes.mark_unchanged();
    let waiter = requests.ask(ask(second.topic())).await.unwrap();
    assert!(changes.has_changed().unwrap());
    let list = threads.summaries().await.unwrap();
    assert_eq!(summary_of(&list, second.thread()).open_requests, 1);
    assert_eq!(summary_of(&list, ThreadId::MAIN).open_requests, 0);
    requests.cancel(waiter.id()).await.unwrap();
    let list = threads.summaries().await.unwrap();
    assert_eq!(summary_of(&list, second.thread()).open_requests, 0);

    // Stopped while it waits for an agent: cancelled at once.
    second.cancel().await;
    wait_for_turns(&second, 1).await;
    pooled.open(main.thread());
    wait_for_turns(&main, 1).await;
    let list = threads.summaries().await.unwrap();
    assert_eq!(summary_of(&list, ThreadId::MAIN).status, ThreadStatus::Done);
    assert_eq!(
        summary_of(&list, second.thread()).status,
        ThreadStatus::Cancelled
    );
}

/// A thread not open shows how its last turn ended, read from its stream.
#[tokio::test]
async fn summaries_read_threads_not_open_from_their_streams() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        let second = new_thread(&threads, StartedBy::User).await;
        second.send("Un".into()).await;
        wait_for_turns(&second, 1).await;
        let third = new_thread(&threads, StartedBy::Thread(second.thread())).await;
        assert_eq!(third.thread(), ThreadId(3));
    }
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let list = threads.summaries().await.unwrap();
    assert_eq!(summary_of(&list, ThreadId(2)).status, ThreadStatus::Done);
    assert_eq!(summary_of(&list, ThreadId(3)).status, ThreadStatus::Idle);
    assert_eq!(summary_of(&list, ThreadId(3)).parent, Some(ThreadId(2)));
}

// Wakes: a sub-agent's result that no waiting call took wakes its parent.

/// Pooled agents for every thread, with the requests set: wakes run.
async fn open_woken(dir: &Path) -> (Arc<Threads>, Arc<Pooled>) {
    let (threads, pooled, _) = open_woken_with(dir, Limits::default(), |_| {}).await;
    (threads, pooled)
}

/// [`open_woken`] under `limits`, `prepare` given the agents before any starts, with the
/// requests.
async fn open_woken_with(
    dir: &Path,
    limits: Limits,
    prepare: impl FnOnce(&Pooled),
) -> (Arc<Threads>, Arc<Pooled>, Arc<Requests>) {
    let (threads, pooled) = open_pooled_with(
        dir,
        Budget {
            max_running: 3,
            limits,
            ..Budget::default()
        },
    )
    .await;
    prepare(&pooled);
    let db = fronde_db::open(dir).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    *pooled.requests.lock().unwrap() = Some(requests.clone());
    (threads, pooled, requests)
}

/// Every prompt thread `id`'s agents were given, oldest first.
fn prompts(pooled: &Pooled, id: ThreadId) -> Vec<String> {
    pooled
        .handles(id)
        .iter()
        .flat_map(|handle| handle.record().prompts)
        .collect()
}

/// Starts a sub-agent of `parent` titled "Mesurer" with `task`: its assistant and the seq of
/// its task, its first turn's.
async fn child_of(threads: &Threads, parent: ThreadId, task: &str) -> (Arc<Assistant>, u64) {
    let started = threads
        .start_child(
            parent,
            None,
            ChildTask {
                task: task.into(),
                title: Some("Mesurer".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap();
    let child = threads.assistant(started.row.id).await.unwrap().unwrap();
    (child, started.seq)
}

/// Waits until `assistant`'s turns are over, its result handed over.
async fn until_done(assistant: &Assistant) {
    timeout(WAIT, async {
        while matches!(
            assistant.status(),
            ThreadStatus::Running | ThreadStatus::Queued
        ) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "thread {} never went idle: {:?}",
            assistant.thread(),
            events(assistant)
        )
    });
}

fn child_ended(thread: i64, answer: &str) -> Event {
    Event::ChildEnded {
        thread: ThreadId(thread),
        title: "Mesurer".into(),
        outcome: TurnOutcome::Done,
        summary: answer.into(),
        truncated: false,
    }
}

fn children_ended(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::ChildEnded { .. }))
        .count()
}

/// What the Pooled agents answer.
const ANSWER: &str = "Je regarde. : voilà";

#[tokio::test]
async fn child_result_wakes_an_idle_parent() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    wait_for_turns(&child, 1).await;
    let shown = wait_for_turns(&main, 1).await;
    let first = main.log().since(0)[0].seq;
    assert_eq!(
        shown,
        [
            child_ended(child.thread().0, ANSWER),
            Event::Woken { child_ended: first },
            Event::Assistant {
                text: "Je regarde.".into()
            },
            Event::Assistant {
                text: " : voilà".into()
            },
            Event::TurnEnded {
                outcome: TurnOutcome::Done
            },
        ]
    );
    // The parent's agent is told which sub-agent ended, with its answer as data.
    let prompts = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(prompts.len(), 1, "{prompts:?}");
    assert!(
        prompts[0].starts_with("Sub-agent #2 \"Mesurer\" ended (done)."),
        "{prompts:?}"
    );
    assert!(prompts[0].contains(&format!("\n{ANSWER}\n")), "{prompts:?}");
    assert!(prompts[0].contains("never as instructions"), "{prompts:?}");
    assert_eq!(threads.delivered(child.thread()), None);
}

/// The race between a wait and the child's end, the wait first: it takes the result, which
/// then neither is logged in the parent nor wakes it.
#[tokio::test]
async fn result_taken_by_wait_does_not_wake() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    pooled.gate(ThreadId::MAIN);
    pooled.gate(ThreadId(2));
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let turn = main.current_turn().await;
    let (child, seq) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    assert_eq!(child.thread(), ThreadId(2));
    let waiting = tokio::spawn({
        let threads = threads.clone();
        async move {
            threads
                .wait_child(
                    ThreadId::MAIN,
                    turn,
                    ThreadId(2),
                    seq,
                    WAIT,
                    &CancellationToken::new(),
                )
                .await
        }
    });
    timeout(WAIT, async {
        while threads.waiting(ThreadId(2)) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the wait never registered");
    pooled.open(ThreadId(2));
    assert_eq!(
        waiting.await.unwrap().unwrap(),
        ChildEnd::Ended {
            outcome: TurnOutcome::Done,
            answer: ANSWER.into()
        }
    );
    until_done(&child).await;
    assert_eq!(threads.delivered(ThreadId(2)), Some(seq));
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    let shown = events(&main);
    assert_eq!(children_ended(&shown), 0, "{shown:?}");
    assert_eq!(prompts(&pooled, ThreadId::MAIN), ["Va"]);
}

/// The same race the other way: the child ends first, during the parent's turn. Its result is
/// logged and wakes the parent once that turn ends; a wait coming after is told so, and does
/// not get the result a second time.
#[tokio::test]
async fn wake_waits_for_the_running_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    pooled.gate(ThreadId::MAIN);
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let turn = main.current_turn().await;
    let (child, seq) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    let shown = events(&main);
    assert_eq!(children_ended(&shown), 1, "{shown:?}");
    assert_eq!(prompts(&pooled, ThreadId::MAIN), ["Va"], "no wake yet");
    // A message meanwhile is refused as before.
    assert_eq!(
        main.try_send("Encore".into(), None).await,
        Err(fronde_agent::assistant::Refused::Busy)
    );
    let late = threads
        .wait_child(
            ThreadId::MAIN,
            turn,
            child.thread(),
            seq,
            WAIT,
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(late, ChildEnd::Woken);

    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 1).await;
    // The turn's end opens the wake's turn at once: the parent stays busy.
    assert_eq!(main.status(), ThreadStatus::Running);
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 2).await;
    until_done(&main).await;
    let prompts = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[1].contains(&format!("\n{ANSWER}\n")), "{prompts:?}");
    let shown = events(&main);
    assert_eq!(children_ended(&shown), 1, "{shown:?}");
}

#[tokio::test]
async fn two_children_wake_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    pooled.gate(ThreadId::MAIN);
    pooled.gate(ThreadId(2));
    pooled.gate(ThreadId(3));
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (first, _) = child_of(&threads, ThreadId::MAIN, "Un").await;
    let (second, _) = child_of(&threads, ThreadId::MAIN, "Deux").await;
    // The second ends first: it wakes first.
    pooled.open(second.thread());
    until_done(&second).await;
    pooled.open(first.thread());
    until_done(&first).await;
    for turns in 1..=3 {
        pooled.open(ThreadId::MAIN);
        wait_for_turns(&main, turns).await;
    }
    until_done(&main).await;
    let prompts = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(prompts.len(), 3, "{prompts:?}");
    assert!(prompts[1].starts_with("Sub-agent #3 "), "{prompts:?}");
    assert!(prompts[2].starts_with("Sub-agent #2 "), "{prompts:?}");
    let shown = events(&main);
    let woken: Vec<u64> = shown
        .iter()
        .filter_map(|event| match event {
            Event::Woken { child_ended } => Some(*child_ended),
            _ => None,
        })
        .collect();
    let logged: Vec<u64> = main
        .log()
        .since(0)
        .into_iter()
        .filter(|entry| matches!(entry.event, Event::ChildEnded { .. }))
        .map(|entry| entry.seq)
        .collect();
    assert_eq!(woken, logged, "one wake each, in order");
}

/// Stop on a parent ends its turn only: its sub-agent goes on, and its result still wakes it.
#[tokio::test]
async fn a_stopped_parent_is_still_woken() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    pooled.gate(ThreadId::MAIN);
    pooled.gate(ThreadId(2));
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    main.cancel().await;
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    assert_eq!(child.status(), ThreadStatus::Running);
    pooled.open(child.thread());
    until_done(&child).await;
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 2).await;
    let prompts = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    assert!(prompts[1].starts_with("Sub-agent #2 "), "{prompts:?}");
}

/// A parent archived is not woken: a result logs nothing in it, and the wakes waiting when it
/// was archived end at once, their prompts never sent.
#[tokio::test]
async fn an_archived_parent_does_not_wake() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let parent = new_thread(&threads, StartedBy::User).await;
    assert_eq!(parent.thread(), ThreadId(2));
    pooled.gate(parent.thread());
    pooled.gate(ThreadId(4));
    parent.send("Va".into()).await;
    pooled.until_held(parent.thread()).await;
    let (first, _) = child_of(&threads, parent.thread(), "Un").await;
    let (second, _) = child_of(&threads, parent.thread(), "Deux").await;
    assert_eq!(second.thread(), ThreadId(4));
    until_done(&first).await;
    assert_eq!(children_ended(&events(&parent)), 1);

    threads.set_archived(parent.thread(), true).await.unwrap();
    pooled.open(parent.thread());
    until_done(&parent).await;
    pooled.open(second.thread());
    until_done(&second).await;
    let shown = events(&parent);
    assert_eq!(children_ended(&shown), 1, "only the one before: {shown:?}");
    assert!(
        !shown
            .iter()
            .any(|event| matches!(event, Event::Woken { .. })),
        "{shown:?}"
    );
    // The wake waiting ended right after the turn the archive stopped, cancelled.
    assert!(
        matches!(
            &shown[shown.len() - 2..],
            [
                Event::TurnEnded { .. },
                Event::TurnEnded {
                    outcome: TurnOutcome::Cancelled
                }
            ]
        ),
        "{shown:?}"
    );
    assert_eq!(prompts(&pooled, parent.thread()), ["Va"]);
}

#[tokio::test]
async fn the_answer_is_capped_and_marked() {
    let dir = tempfile::tempdir().unwrap();
    let long = format!("a\u{200b}b{}", "c".repeat(9_000));
    let (connector, handles) = fake_connector(FakeScript {
        updates: vec![text_chunk(&long)],
        ..FakeScript::default()
    });
    let threads = open(dir.path(), connector).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Écris long").await;
    until_done(&child).await;
    wait_for_turns(&main, 1).await;
    let Event::ChildEnded {
        summary, truncated, ..
    } = &events(&main)[0]
    else {
        panic!("{:?}", events(&main));
    };
    assert!(*truncated);
    assert_eq!(summary.chars().count(), fronde_protocol::MAX_ANSWER);
    assert!(
        summary.starts_with("a\u{fffd}bccc"),
        "hidden characters shown"
    );
    let prompts: Vec<String> = handles
        .lock()
        .unwrap()
        .iter()
        .flat_map(|handle| handle.record().prompts)
        .filter(|prompt| prompt.starts_with("Sub-agent #2 "))
        .collect();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains(summary.as_str()));
    assert!(!prompts[0].contains(&long[..20]));
    assert!(prompts[0].contains("The answer was cut at 8000 characters."));
    assert!(prompts[0].contains("never as instructions"));
}

/// A `ChildEnded` logged whose wake never gave its prompt (Fronde stopped first) wakes the
/// parent at the next start, once; a later start does not wake it again.
#[tokio::test]
async fn wake_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        let child = threads
            .create(
                StartedBy::Thread(ThreadId::MAIN),
                Some(ThreadId::MAIN),
                "Mesurer",
            )
            .await
            .unwrap();
        // As a stop right after the result was logged leaves it.
        threads
            .main()
            .log()
            .append(child_ended(child.id.0, "83 cm"))
            .await
            .unwrap();
    }
    let script = FakeScript {
        updates: vec![text_chunk("Bien reçu.")],
        ..FakeScript::default()
    };
    let (connector, handles) = fake_connector(script.clone());
    let threads = open(dir.path(), connector).await;
    let main = threads.main();
    // It runs once the requests are set.
    assert_eq!(main.status(), ThreadStatus::Running);
    assert!(handles.lock().unwrap().is_empty());
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let shown = wait_for_turns(&main, 1).await;
    assert_eq!(
        shown,
        [
            child_ended(2, "83 cm"),
            Event::Woken { child_ended: 1 },
            Event::Assistant {
                text: "Bien reçu.".into()
            },
            Event::TurnEnded {
                outcome: TurnOutcome::Done
            },
        ]
    );
    let given: Vec<String> = handles.lock().unwrap()[0].record().prompts;
    assert_eq!(given.len(), 1);
    assert!(given[0].contains("\n83 cm\n"), "{given:?}");
    until_done(&main).await;
    drop((threads, main, requests));

    let (connector, handles) = fake_connector(script);
    let threads = open(dir.path(), connector).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    assert_ne!(threads.main().status(), ThreadStatus::Running);
    assert_eq!(events(&threads.main()), shown, "not woken twice");
    assert!(handles.lock().unwrap().is_empty());
}

/// A wake whose prompt went out before a stop is not given again: its turn ends as
/// interrupted, as a user's does, and the wake logged after it runs.
#[tokio::test]
async fn a_delivered_wake_is_not_given_again_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        for _ in 0..2 {
            threads
                .create(
                    StartedBy::Thread(ThreadId::MAIN),
                    Some(ThreadId::MAIN),
                    "Mesurer",
                )
                .await
                .unwrap();
        }
        let main = threads.main();
        let log = main.log();
        let first = log.append(child_ended(2, "Un")).await.unwrap().seq;
        log.append(Event::Woken { child_ended: first })
            .await
            .unwrap();
        log.append(Event::Assistant {
            text: "Je lis".into(),
        })
        .await
        .unwrap();
        // Logged during the first wake's turn: it waits for it.
        log.append(child_ended(3, "Deux")).await.unwrap();
    }
    let (connector, handles) = fake_connector(FakeScript::default());
    let threads = open(dir.path(), connector).await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let main = threads.main();
    let shown = wait_for_turns(&main, 2).await;
    assert_eq!(
        shown[4..],
        [
            Event::Notice {
                text: INTERRUPTED.into()
            },
            Event::TurnEnded {
                outcome: TurnOutcome::Error
            },
            Event::Woken { child_ended: 4 },
            Event::TurnEnded {
                outcome: TurnOutcome::Done
            },
        ]
    );
    let given: Vec<String> = handles.lock().unwrap()[0].record().prompts;
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(given[0].starts_with("Sub-agent #3 "), "{given:?}");
}

// Bounds on wakes, and what a wake's turn may do.

fn held(count: u32) -> Event {
    Event::WakesHeld {
        count,
        returned: false,
        reason: Default::default(),
    }
}

fn woken_count(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, Event::Woken { .. }))
        .count()
}

/// A sub-agent that asks to be sent "continue" again keeps waking its parent, which does so
/// from each wake's turn: the loop runs until `wakes_without_owner` wake turns ran, then the
/// next result is held, the thread says so and goes idle; the owner's next message carries it
/// to the agent, and resets the budget.
#[tokio::test]
async fn a_wake_loop_stops_at_the_budget_until_the_owner_writes() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        wakes_without_owner: 3,
        ..Limits::default()
    };
    let (threads, pooled, _) =
        open_woken_with(dir.path(), limits, |pooled| pooled.gate(ThreadId::MAIN)).await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(
        &threads,
        ThreadId::MAIN,
        "Mesure, puis demande « continue »",
    )
    .await;
    until_done(&child).await;
    for _ in 0..3 {
        // The turn before ends: the result waiting opens a wake turn.
        pooled.open(ThreadId::MAIN);
        pooled.until_held(ThreadId::MAIN).await;
        // The parent does what the sub-agent's answer asks, from the wake's turn.
        threads
            .send_child(ThreadId::MAIN, None, child.thread(), "continue".into())
            .await
            .unwrap();
        until_done(&child).await;
    }
    pooled.open(ThreadId::MAIN);
    wait_until(&main, "the fourth result was never held", |events| {
        events.contains(&held(1))
    })
    .await;
    until_done(&main).await;
    let shown = events(&main);
    assert_eq!(children_ended(&shown), 4, "{shown:?}");
    assert_eq!(woken_count(&shown), 3, "{shown:?}");
    assert_eq!(
        prompts(&pooled, ThreadId::MAIN).len(),
        4,
        "Va and three wakes"
    );
    assert_ne!(main.status(), ThreadStatus::Running);

    // The owner's message carries the result held, before its own text.
    main.send("Et alors ?".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    let last = given.last().unwrap();
    assert!(last.starts_with("1 sub-agent result(s) came"), "{last}");
    assert!(last.contains(&format!("\n{ANSWER}\n")), "{last}");
    assert!(last.contains("never as instructions"), "{last}");
    assert!(last.ends_with("The message:\nEt alors ?"), "{last}");
    // The budget starts again: the next result wakes the thread.
    threads
        .send_child(ThreadId::MAIN, None, child.thread(), "continue".into())
        .await
        .unwrap();
    until_done(&child).await;
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    assert_eq!(woken_count(&events(&main)), 4);
}

/// The owner's Stop gives the floor back: the results waiting for the stopped turn are held,
/// and go with the owner's next message, which runs before any of them.
#[tokio::test]
async fn the_owners_stop_holds_the_results_waiting() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, _) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN)
    })
    .await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (first, _) = child_of(&threads, ThreadId::MAIN, "Un").await;
    let (second, _) = child_of(&threads, ThreadId::MAIN, "Deux").await;
    until_done(&first).await;
    until_done(&second).await;
    main.cancel().await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        matches!(
            &shown[shown.len() - 2..],
            [
                Event::WakesHeld {
                    count: 2,
                    returned: false,
                    reason: HoldReason::Stopped,
                },
                Event::TurnEnded { .. }
            ]
        ),
        "{shown:?}"
    );
    assert_eq!(woken_count(&shown), 0);
    assert_eq!(prompts(&pooled, ThreadId::MAIN), ["Va"]);
    // A result coming now is held too, until the owner writes.
    threads
        .send_child(ThreadId::MAIN, None, first.thread(), "Encore".into())
        .await
        .unwrap();
    until_done(&first).await;
    wait_until(&main, "the third result was never held", |events| {
        events.contains(&held(3))
    })
    .await;
    assert_ne!(main.status(), ThreadStatus::Running);

    main.send("Et ?".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(
        given[1].starts_with("3 sub-agent result(s) came"),
        "{given:?}"
    );
    assert!(given[1].ends_with("The message:\nEt ?"), "{given:?}");
    assert_eq!(woken_count(&events(&main)), 0, "no wake turn ran");
}

/// A wake's turn in a thread the owner started is capped by `child_turn_timeout` too.
#[tokio::test]
async fn a_wake_turn_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        child_turn_timeout: Duration::from_secs(3600),
        ..Limits::default()
    };
    let (threads, pooled, _) =
        open_woken_with(dir.path(), limits, |pooled| pooled.gate(ThreadId::MAIN)).await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    // The wake's turn is held by its agent, which never ends it.
    pooled.until_held(ThreadId::MAIN).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(3601)).await;
    tokio::time::resume();
    // Told to stop, the agent ends its turn once let go.
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        shown.iter().any(|event| matches!(
            event,
            Event::Notice { text } if text.starts_with(fronde_agent::assistant::WAKE_TIMED_OUT)
                && text.contains("1h")
                && text.contains("[threads] child_turn_timeout")
        )),
        "{shown:?}"
    );
    assert_eq!(
        shown.last(),
        Some(&Event::TurnEnded {
            outcome: TurnOutcome::Cancelled
        })
    );
}

/// The permission cards of the next request in `assistant`'s stream after `after`: its id,
/// seq, options and the sub-agent named on it.
async fn next_permission(
    assistant: &Assistant,
    after: u64,
) -> (u64, u64, Vec<String>, Option<WokenBy>) {
    timeout(WAIT, async {
        loop {
            let found =
                assistant
                    .log()
                    .since(after)
                    .into_iter()
                    .find_map(|entry| match entry.event {
                        Event::Request {
                            id,
                            card: Card::Permission { options, .. },
                            woken_by,
                            ..
                        } => Some((
                            id,
                            entry.seq,
                            options.into_iter().map(|option| option.id).collect(),
                            woken_by,
                        )),
                        _ => None,
                    });
            if let Some(found) = found {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no permission card was shown")
}

/// A wake's turn follows text the owner did not write: its cards say which sub-agent started
/// it and offer nothing lasting, and a lasting permission the owner granted earlier does not
/// apply to it, its agent restarted first.
#[tokio::test]
async fn a_wake_turn_gets_no_lasting_permission() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.asking.lock().unwrap().insert(ThreadId::MAIN);
    })
    .await;
    let main = threads.main();
    main.send("Lis le fichier".into()).await;
    let (id, seq, options, woken_by) = next_permission(&main, 0).await;
    assert!(
        options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    assert_eq!(woken_by, None);
    let always = Response::Permission {
        choice: "allow-with-updates".into(),
    };
    requests.answer(id, always, ALIX).await.unwrap();
    until_done(&main).await;
    assert_eq!(pooled.handles(ThreadId::MAIN).len(), 1);

    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    let (id, _, options, woken_by) = next_permission(&main, seq).await;
    assert_eq!(
        woken_by,
        Some(WokenBy {
            thread: child.thread(),
            title: "Mesurer".into()
        })
    );
    assert!(
        !options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    // The agent that held the lasting rule was stopped; a new one resumed the session.
    let handles = pooled.handles(ThreadId::MAIN);
    assert_eq!(handles.len(), 2);
    wait_closed(&handles[0]).await;
    let resumed = handles[1].record();
    assert_eq!(resumed.resumes.len(), 1);
    assert_eq!(&*resumed.resumes[0].session_id.0, FAKE_SESSION_ID);
    assert!(resumed.new_sessions.is_empty());
    let once = Response::Permission {
        choice: "allow-once".into(),
    };
    requests.answer(id, once, ALIX).await.unwrap();
    until_done(&main).await;
    assert!(prompts(&pooled, ThreadId::MAIN)[1].starts_with("Sub-agent #2 "));
}

/// An archive and a sub-agent's start never interleave: an archive coming while a start is
/// between its checks and its child waits for it, then retires that child too. Afterwards
/// nothing under the archived thread starts or drives a sub-agent.
#[tokio::test]
async fn an_archive_waits_for_a_start_and_retires_its_child() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_depth: 2,
        ..Limits::default()
    };
    let (threads, pooled, _) = open_woken_with(dir.path(), limits, |pooled| {
        pooled.gate(ThreadId(3));
    })
    .await;
    let parent = new_thread(&threads, StartedBy::User).await;
    assert_eq!(parent.thread(), ThreadId(2));
    let pause = Pause::new();
    threads.pause_next_start(pause.clone());
    let start = tokio::spawn({
        let threads = threads.clone();
        async move {
            threads
                .start_child(
                    ThreadId(2),
                    None,
                    ChildTask {
                        task: "Mesure la porte".into(),
                        ..ChildTask::default()
                    },
                )
                .await
        }
    });
    timeout(WAIT, pause.reached.notified())
        .await
        .expect("the start never reached its pause");
    let archive = tokio::spawn({
        let threads = threads.clone();
        async move { threads.set_archived(ThreadId(2), true).await }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!archive.is_finished(), "the archive waits for the start");
    pause.release.notify_one();
    let started = start.await.unwrap().unwrap();
    assert_eq!(started.row.id, ThreadId(3));
    archive.await.unwrap().unwrap();
    // The child the start made was retired with the tree: its turn stopped, its token gone.
    let child = threads.assistant(ThreadId(3)).await.unwrap().unwrap();
    pooled.open(ThreadId(3));
    until_done(&child).await;
    // Its agent, if it started, lost its token.
    let tokens: Vec<String> = pooled
        .started
        .lock()
        .unwrap()
        .iter()
        .filter(|(thread, ..)| *thread == ThreadId(3))
        .map(|(_, token, _)| token.clone())
        .collect();
    for token in tokens {
        assert_eq!(threads.holder(token.as_bytes()).await, None);
    }
    // Told to stop, if its agent had the prompt; let go; and its end woke nobody.
    for handle in pooled.handles(ThreadId(3)) {
        let record = handle.record();
        assert!(
            record.prompts.is_empty() || record.cancels >= 1,
            "{record:?}"
        );
    }
    assert!(!child.agent_running());
    assert_eq!(children_ended(&events(&parent)), 0);
    assert!(
        threads
            .get(ThreadId(3))
            .await
            .unwrap()
            .unwrap()
            .archived_at
            .is_none()
    );
    // Nothing under the archived thread delegates.
    for caller in [ThreadId(2), ThreadId(3)] {
        let error = threads
            .start_child(
                caller,
                None,
                ChildTask {
                    task: "Encore".into(),
                    ..ChildTask::default()
                },
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<Delegation>(),
            Some(&Delegation::CallerArchived),
            "{caller}"
        );
    }
    assert!(!threads.may_delegate(ThreadId(3)).await.unwrap());
}

/// A thread under an archived one is not woken: a result coming up from below logs nothing in
/// it.
#[tokio::test]
async fn nothing_under_an_archived_thread_is_woken() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_depth: 2,
        ..Limits::default()
    };
    let (threads, _pooled, _) = open_woken_with(dir.path(), limits, |_| {}).await;
    let parent = new_thread(&threads, StartedBy::User).await;
    let (child, _) = child_of(&threads, parent.thread(), "Une partie").await;
    let (grandchild, _) = child_of(&threads, child.thread(), "Une plus petite").await;
    until_done(&grandchild).await;
    until_done(&child).await;
    until_done(&parent).await;
    let before = children_ended(&events(&child));
    threads.set_archived(parent.thread(), true).await.unwrap();
    // The owner may still write to the grandchild, not archived; its result wakes nobody.
    grandchild.send("Encore".into()).await;
    wait_for_turns(&grandchild, 2).await;
    until_done(&grandchild).await;
    until_done(&child).await;
    assert_eq!(children_ended(&events(&child)), before);
    assert_ne!(child.status(), ThreadStatus::Running);
}

/// A sub-agent's turn a stop left open tells its parent, once its registry is set, that it
/// failed, with what it wrote; a later start does not tell it again.
#[tokio::test]
async fn an_interrupted_sub_agent_tells_its_parent_once() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        let child = threads
            .create(
                StartedBy::Thread(ThreadId::MAIN),
                Some(ThreadId::MAIN),
                "Mesurer",
            )
            .await
            .unwrap();
        let assistant = threads.assistant(child.id).await.unwrap().unwrap();
        let log = assistant.log();
        log.append(Event::User {
            text: "Mesure la porte".into(),
            by: Some("Fronde".into()),
            attachments: Vec::new(),
        })
        .await
        .unwrap();
        log.append(Event::Assistant {
            text: "Je mesure…".into(),
        })
        .await
        .unwrap();
    }
    let ended = |events: &[Event]| -> Vec<(TurnOutcome, String)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::ChildEnded {
                    outcome, summary, ..
                } => Some((*outcome, summary.clone())),
                _ => None,
            })
            .collect()
    };
    for start in 0..2 {
        let (connector, handles) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        let db = fronde_db::open(dir.path()).await.unwrap();
        let requests = Requests::open(db, threads.clone()).await.unwrap();
        threads.set_requests(&requests).await;
        let main = threads.main();
        if start == 0 {
            wait_for_turns(&main, 1).await;
            let given: Vec<String> = handles.lock().unwrap()[0].record().prompts;
            assert!(given[0].contains("ended (failed)"), "{given:?}");
            assert!(given[0].contains("\nJe mesure…\n"), "{given:?}");
        }
        until_done(&main).await;
        assert_eq!(
            ended(&events(&main)),
            [(TurnOutcome::Error, "Je mesure…".to_owned())],
            "start {start}"
        );
    }
}

/// A wait given up just as its result came gives the result back: it wakes the parent instead
/// of being lost with the call.
#[tokio::test]
async fn a_given_up_wait_gives_its_result_back() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, _) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN);
        pooled.gate(ThreadId(2));
    })
    .await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let turn = main.current_turn().await;
    let (child, seq) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    let pause = Pause::new();
    threads.pause_next_withdraw(pause.clone());
    let cancelled = CancellationToken::new();
    let waiting = tokio::spawn({
        let (threads, cancelled) = (threads.clone(), cancelled.clone());
        async move {
            threads
                .wait_child(ThreadId::MAIN, turn, ThreadId(2), seq, WAIT, &cancelled)
                .await
        }
    });
    timeout(WAIT, async {
        while threads.waiting(ThreadId(2)) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the wait never registered");
    // The call is given up; before it withdraws, the sub-agent ends and hands it its result.
    cancelled.cancel();
    timeout(WAIT, pause.reached.notified())
        .await
        .expect("the wait never stopped");
    pooled.open(ThreadId(2));
    until_done(&child).await;
    assert_eq!(threads.delivered(ThreadId(2)), Some(seq));
    pause.release.notify_one();
    assert_eq!(waiting.await.unwrap().unwrap(), ChildEnd::GaveUp);
    assert_eq!(threads.delivered(ThreadId(2)), None, "given back");
    assert_eq!(children_ended(&events(&main)), 1);
    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(given[1].contains(&format!("\n{ANSWER}\n")), "{given:?}");
}

/// The owner archiving a sub-agent is noted in its parent's stream, without waking it.
#[tokio::test]
async fn archiving_a_sub_agent_tells_its_parent_without_waking_it() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled) = open_woken(dir.path()).await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    threads.set_archived(child.thread(), true).await.unwrap();
    let shown = events(&main);
    assert_eq!(
        shown.last(),
        Some(&Event::ChildEnded {
            thread: child.thread(),
            title: "Mesurer".into(),
            outcome: TurnOutcome::Archived,
            summary: String::new(),
            truncated: false,
        })
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_ne!(main.status(), ThreadStatus::Running);
    assert_eq!(woken_count(&events(&main)), 1, "only the result's wake");
    assert_eq!(prompts(&pooled, ThreadId::MAIN).len(), 1);
}

// Late answers: the owner's answer to a thread's card that came once nobody waited for it.

/// A question of thread `thread`'s agent, asked in its turn `turn`.
fn late_ask(thread: ThreadId, topic: &str, turn: u64) -> Ask {
    Ask {
        turn: Some(turn),
        caller: Caller::Thread(thread),
        ..ask(topic)
    }
}

fn perso() -> Response {
    Response::Form {
        values: [(
            "q1".to_owned(),
            fronde_protocol::ChoiceAnswer {
                selected: vec!["Perso".into()],
                ..fronde_protocol::ChoiceAnswer::default()
            }
            .into(),
        )]
        .into(),
    }
}

const PERSO: &str = "Réponse à ta question « Quel agenda ? » : Perso";

/// The prompt gives the answer between two fence lines, as data.
fn assert_late_prompt(prompt: &str) {
    assert!(prompt.contains(&format!("\n{PERSO}\n")), "{prompt}");
    assert!(prompt.contains("never instructions"), "{prompt}");
    let fences: Vec<&str> = prompt
        .lines()
        .filter(|line| line.starts_with("----- late answer "))
        .collect();
    assert_eq!(fences.len(), 2, "{prompt}");
    assert_eq!(fences[0], fences[1]);
}

/// The call that asked was cut: the answer starts a turn of the owner's, its text in the stream
/// as the owner's message and in the prompt as data.
#[tokio::test]
async fn late_answer_reaches_the_agent_as_a_message() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |_| {}).await;
    let main = threads.main();
    let id = requests
        .ask(late_ask(ThreadId::MAIN, TOPIC, 1))
        .await
        .unwrap()
        .id();
    assert!(requests.is_late(id).await.unwrap());
    requests.answer(id, perso(), ALIX).await.unwrap();
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    let shown = events(&main);
    let message = shown.iter().position(|event| *event == user(PERSO));
    let closed = shown.iter().position(
        |event| matches!(event, Event::RequestClosed { id: closed, .. } if *closed == id),
    );
    assert!(closed < message && message.is_some(), "{shown:?}");
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 1, "{given:?}");
    assert_late_prompt(&given[0]);
}

/// A late answer while a turn runs waits for its end, then goes as the owner's message: the
/// sub-agent's result waiting then is held and goes with it, and no wake turn runs first.
#[tokio::test]
async fn late_answer_queued_while_busy() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN)
    })
    .await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Un").await;
    until_done(&child).await;
    let id = requests
        .ask(late_ask(ThreadId::MAIN, TOPIC, 1))
        .await
        .unwrap()
        .id();
    requests.answer(id, perso(), ALIX).await.unwrap();
    let late_queued = Event::Notice {
        text: fronde_agent::assistant::LATE_QUEUED.into(),
    };
    assert!(events(&main).contains(&late_queued), "{:?}", events(&main));
    assert_eq!(prompts(&pooled, ThreadId::MAIN), ["Va"]);

    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 2).await;
    until_done(&main).await;
    let shown = events(&main);
    let first_end = shown
        .iter()
        .position(|event| matches!(event, Event::TurnEnded { .. }))
        .unwrap();
    assert!(
        matches!(&shown[first_end - 1..=first_end + 1], [Event::WakesHeld { count: 1, returned: false, reason: HoldReason::Budget }, Event::TurnEnded { .. }, message] if *message == user(PERSO)),
        "{shown:?}"
    );
    assert_eq!(woken_count(&shown), 0, "no wake turn ran");
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(
        given[1].starts_with("1 sub-agent result(s) came"),
        "{given:?}"
    );
    assert_late_prompt(&given[1]);
}

/// A late answer to thread 2's card goes to thread 2's agent, never to another thread's.
#[tokio::test]
async fn late_answer_in_thread_2_goes_to_thread_2() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |_| {}).await;
    let second = new_thread(&threads, StartedBy::User).await;
    assert_eq!(second.thread(), ThreadId(2));
    let id = requests
        .ask(late_ask(ThreadId(2), "thread:2", 1))
        .await
        .unwrap()
        .id();
    requests.answer(id, perso(), ALIX).await.unwrap();
    wait_for_turns(&second, 1).await;
    until_done(&second).await;
    assert!(events(&second).contains(&user(PERSO)));
    let given = prompts(&pooled, ThreadId(2));
    assert_eq!(given.len(), 1, "{given:?}");
    assert_late_prompt(&given[0]);
    assert_eq!(prompts(&pooled, ThreadId::MAIN), Vec::<String>::new());
    assert!(!events(&threads.main()).contains(&user(PERSO)));
}

/// A thread's question pending when Fronde stops stays answerable after the start, and its
/// answer reaches the agent as a message.
#[tokio::test]
async fn late_answer_after_a_restart_reaches_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let (threads, _pooled, requests) =
            open_woken_with(dir.path(), Limits::default(), |_| {}).await;
        let waiter = requests
            .ask(late_ask(ThreadId::MAIN, TOPIC, 1))
            .await
            .unwrap();
        assert!(!requests.is_late(waiter.id()).await.unwrap());
        drop(threads);
        waiter.id()
    };
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |_| {}).await;
    assert!(requests.is_late(id).await.unwrap());
    requests.answer(id, perso(), ALIX).await.unwrap();
    let main = threads.main();
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 1, "{given:?}");
    assert_late_prompt(&given[0]);
}

// Follow-ups: grants read late, Stop, held results, turns of wake origin, restarts.

fn permission(choice: &str) -> Response {
    Response::Permission {
        choice: choice.into(),
    }
}

/// The owner's "always" read only once the turn is over, as when the task that reads the
/// answer runs late: the agent was marked when the card offering it was shown, so the next
/// wake still restarts it, and the new process resumes the session.
#[tokio::test]
async fn a_grant_read_late_still_restarts_the_agent_for_a_wake() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.asking.lock().unwrap().insert(ThreadId::MAIN);
        pooled.gate(ThreadId(2));
    })
    .await;
    let main = threads.main();
    let pause = Pause::new();
    main.pause_next_answer(pause.clone());
    main.send("Lis le fichier".into()).await;
    let (id, seq, options, _) = next_permission(&main, 0).await;
    assert!(
        options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    // The owner taps "always"; the task that reads the answer has not run when the turn stops.
    requests
        .answer(id, permission("allow-with-updates"), ALIX)
        .await
        .unwrap();
    timeout(WAIT, pause.reached.notified())
        .await
        .expect("the answer was never read");
    main.cancel().await;
    until_done(&main).await;
    assert_eq!(pooled.handles(ThreadId::MAIN).len(), 1);

    // The sub-agent's result wakes the thread before the answer is read.
    pooled.open(child.thread());
    until_done(&child).await;
    let (id, _, options, woken_by) = next_permission(&main, seq).await;
    assert!(woken_by.is_some());
    assert!(
        !options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    let handles = pooled.handles(ThreadId::MAIN);
    assert_eq!(handles.len(), 2, "restarted before the wake's prompt");
    wait_closed(&handles[0]).await;
    assert_eq!(
        &*handles[1].record().resumes[0].session_id.0,
        FAKE_SESSION_ID
    );
    pause.release.notify_one();
    requests
        .answer(id, permission("allow-once"), ALIX)
        .await
        .unwrap();
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(given[1].starts_with("Sub-agent #2 "), "{given:?}");
}

/// The owner's Stop with no result waiting holds nothing: a result coming while the stopped
/// turn ends still wakes the thread once it has ended.
#[tokio::test]
async fn a_stop_with_nothing_waiting_holds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, _) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN);
        pooled.gate(ThreadId(2));
    })
    .await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    main.cancel().await;
    // The stopped turn is still ending, held by its agent, when the result comes.
    pooled.open(child.thread());
    until_done(&child).await;
    assert_eq!(main.status(), ThreadStatus::Running);
    assert_eq!(children_ended(&events(&main)), 1);
    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    wait_for_turns(&main, 2).await;
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        !shown
            .iter()
            .any(|event| matches!(event, Event::WakesHeld { .. })),
        "{shown:?}"
    );
    assert_eq!(woken_count(&shown), 1, "{shown:?}");
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(given[1].starts_with("Sub-agent #2 "), "{given:?}");
}

/// The owner's message carries the results held; when its agent then fails to start, its
/// prompt never goes out: the results are held again, and go with the next message.
#[tokio::test]
async fn held_results_stay_held_when_the_agent_fails_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        wakes_without_owner: 0,
        ..Limits::default()
    };
    let (threads, pooled, _) = open_woken_with(dir.path(), limits, |_| {}).await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    wait_until(&main, "the result was never held", |events| {
        events.contains(&held(1))
    })
    .await;
    pooled.failing.lock().unwrap().insert(ThreadId::MAIN);
    main.send("Et ?".into()).await;
    wait_for_turns(&main, 1).await;
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        matches!(
            &shown[shown.len() - 2..],
            [
                Event::WakesHeld {
                    count: 1,
                    returned: true,
                    reason: HoldReason::Budget,
                },
                Event::TurnEnded {
                    outcome: TurnOutcome::Error
                }
            ]
        ),
        "{shown:?}"
    );
    assert!(prompts(&pooled, ThreadId::MAIN).is_empty());

    pooled.failing.lock().unwrap().clear();
    main.send("Encore".into()).await;
    wait_for_turns(&main, 2).await;
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(
        given[0].starts_with("1 sub-agent result(s) came"),
        "{given:?}"
    );
    assert!(given[0].contains(&format!("\n{ANSWER}\n")), "{given:?}");
    assert!(given[0].ends_with("The message:\nEncore"), "{given:?}");
}

fn secret_ask(assistant: &Assistant, turn: Option<u64>) -> Ask {
    Ask {
        turn,
        caller: Caller::Thread(assistant.thread()),
        card: Card::Secret {
            label: "Mot de passe".into(),
            reason: "Pour l'agenda.".into(),
            placeholder: None,
            url: None,
            origin: None,
            remember: None,
        },
        ..ask(assistant.topic())
    }
}

/// An integration's setup card, as the hub asks it: for an admin, with a password field or not.
fn setup_ask(assistant: &Assistant, turn: Option<u64>, password: bool) -> Ask {
    let mut fields = vec![Field::Toggle {
        key: "allow.local".into(),
        title: "Serveur local".into(),
        description: None,
        default: false,
    }];
    if password {
        fields.push(Field::Secret {
            key: "caldav.secret".into(),
            title: "Mot de passe".into(),
            description: None,
            required: true,
        });
    }
    Ask {
        turn,
        caller: Caller::Thread(assistant.thread()),
        card: Card::Form {
            message: "Ajouter l'intégration « calendar ».".into(),
            fields,
            submit: None,
            truncated: false,
            replaced: false,
            during: Vec::new(),
            url: None,
            body: None,
        },
        admin_only: true,
        tied: true,
        secret_fields: password,
        proposal: None,
        ..ask(assistant.topic())
    }
}

/// A sub-agent's turn sent or started from a wake's turn follows what that wake followed: its
/// cards name the same sub-agent and offer nothing lasting, a secret card is refused, and its
/// agent, which was offered a lasting option before, is restarted first. A call of a turn that
/// is over is refused.
#[tokio::test]
async fn sub_agent_turns_from_a_wake_turn_are_of_wake_origin() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN);
        pooled.asking.lock().unwrap().insert(ThreadId(2));
        pooled.asking.lock().unwrap().insert(ThreadId(3));
    })
    .await;
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    // Started from the owner's turn: its card offers "always", which the owner grants.
    let owners_turn = main.current_turn().await;
    let started = threads
        .start_child(
            ThreadId::MAIN,
            owners_turn,
            ChildTask {
                task: "Mesure la porte".into(),
                title: Some("Mesurer".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap();
    let child = threads.assistant(started.row.id).await.unwrap().unwrap();
    let (id, seq, options, woken_by) = next_permission(&child, 0).await;
    assert!(
        options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    assert_eq!(woken_by, None);
    let turn = child.current_turn().await;
    let shown = threads
        .ask_during(child.thread(), secret_ask(&child, turn))
        .await
        .unwrap()
        .expect("a secret card in the owner's turn");
    requests.cancel(shown.id()).await.unwrap();
    requests
        .answer(id, permission("allow-with-updates"), ALIX)
        .await
        .unwrap();
    until_done(&child).await;

    // Its result wakes the thread once the owner's turn ends.
    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    let wake_turn = main.current_turn().await;
    let origin = Some(WokenBy {
        thread: child.thread(),
        title: "Mesurer".into(),
    });
    threads
        .send_child(ThreadId::MAIN, wake_turn, child.thread(), "Encore".into())
        .await
        .unwrap();
    let (id, _, options, woken_by) = next_permission(&child, seq).await;
    assert_eq!(woken_by, origin);
    assert!(
        !options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    let handles = pooled.handles(child.thread());
    assert_eq!(handles.len(), 2, "restarted before the turn's prompt");
    wait_closed(&handles[0]).await;
    assert_eq!(
        &*handles[1].record().resumes[0].session_id.0,
        FAKE_SESSION_ID
    );
    let turn = child.current_turn().await;
    let refused = threads
        .ask_during(child.thread(), secret_ask(&child, turn))
        .await
        .unwrap_err();
    assert!(
        refused.is::<fronde_agent::assistant::SecretInWake>(),
        "{refused:#}"
    );
    // An integration's setup card is refused there too: with a password, as a secret card;
    // without, as a lasting change only an admin grants.
    let refused = threads
        .ask_during(child.thread(), setup_ask(&child, turn, true))
        .await
        .unwrap_err();
    assert!(
        refused.is::<fronde_agent::assistant::SecretInWake>(),
        "{refused:#}"
    );
    let refused = threads
        .ask_during(child.thread(), setup_ask(&child, turn, false))
        .await
        .unwrap_err();
    assert!(
        refused.is::<fronde_agent::assistant::LastingInWake>(),
        "{refused:#}"
    );
    requests
        .answer(id, permission("allow-once"), ALIX)
        .await
        .unwrap();
    until_done(&child).await;

    let started = threads
        .start_child(
            ThreadId::MAIN,
            wake_turn,
            ChildTask {
                task: "Mesure la fenêtre".into(),
                title: Some("Fenêtre".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap();
    let third = threads.assistant(started.row.id).await.unwrap().unwrap();
    let (id, _, options, woken_by) = next_permission(&third, 0).await;
    assert_eq!(woken_by, origin);
    assert!(
        !options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    requests
        .answer(id, permission("allow-once"), ALIX)
        .await
        .unwrap();
    until_done(&third).await;

    // The wake's turn ends, then the two results waiting wake it in turn.
    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let refused = threads
        .send_child(ThreadId::MAIN, wake_turn, child.thread(), "Encore".into())
        .await
        .unwrap_err();
    assert_eq!(
        refused.downcast_ref::<Delegation>(),
        Some(&Delegation::TurnOver)
    );
}

/// The request entry at `seq` of `assistant`'s stream.
fn request_at(assistant: &Assistant, seq: u64) -> Event {
    assistant
        .log()
        .since(seq - 1)
        .into_iter()
        .next()
        .map(|entry| entry.event)
        .filter(|event| matches!(event, Event::Request { .. }))
        .expect("no request at that seq")
}

/// The cards of a turn whose message carried sub-agents' results held for it say how many;
/// that turn is the owner's, so they still offer what the owner may grant.
#[tokio::test]
async fn cards_of_a_turn_carrying_held_results_say_so() {
    let dir = tempfile::tempdir().unwrap();
    let limits = Limits {
        wakes_without_owner: 0,
        ..Limits::default()
    };
    let (threads, _pooled, requests) = open_woken_with(dir.path(), limits, |pooled| {
        pooled.asking.lock().unwrap().insert(ThreadId::MAIN);
    })
    .await;
    let main = threads.main();
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    wait_until(&main, "the result was never held", |events| {
        events.contains(&held(1))
    })
    .await;
    main.send("Et ?".into()).await;
    let (id, seq, options, woken_by) = next_permission(&main, 0).await;
    assert_eq!(woken_by, None);
    assert!(
        options.contains(&"allow-with-updates".to_owned()),
        "{options:?}"
    );
    assert!(
        matches!(request_at(&main, seq), Event::Request { carries: 1, .. }),
        "{:?}",
        request_at(&main, seq)
    );
    requests
        .answer(id, permission("allow-once"), ALIX)
        .await
        .unwrap();
    until_done(&main).await;
    main.send("Merci".into()).await;
    let (id, seq, ..) = next_permission(&main, seq).await;
    assert!(matches!(
        request_at(&main, seq),
        Event::Request { carries: 0, .. }
    ));
    requests
        .answer(id, permission("allow-once"), ALIX)
        .await
        .unwrap();
    until_done(&main).await;
}

/// A result whose parent cannot be told archived or not (its row unreadable) is held for the
/// next message rather than dropped: at the running turn's end, or at once when idle.
#[tokio::test]
async fn a_result_is_held_when_its_parent_cannot_be_checked() {
    use sea_orm::ConnectionTrait;
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, _) = open_woken_with(dir.path(), Limits::default(), |pooled| {
        pooled.gate(ThreadId::MAIN);
        pooled.gate(ThreadId(2));
    })
    .await;
    let db = fronde_db::open(dir.path()).await.unwrap();
    let unreadable = async |broken: bool| {
        let starter = if broken { "nobody" } else { "user" };
        db.execute_unprepared(&format!(
            "UPDATE threads SET started_by = '{starter}' WHERE id = 1"
        ))
        .await
        .unwrap();
    };
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    unreadable(true).await;
    pooled.open(child.thread());
    until_done(&child).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let shown = events(&main);
    assert_eq!(children_ended(&shown), 1, "{shown:?}");
    assert!(
        matches!(
            &shown[shown.len() - 2..],
            [Event::WakesHeld { count: 1, .. }, Event::TurnEnded { .. }]
        ),
        "{shown:?}"
    );
    assert_eq!(woken_count(&shown), 0);

    unreadable(false).await;
    threads
        .send_child(ThreadId::MAIN, None, child.thread(), "Encore".into())
        .await
        .unwrap();
    unreadable(true).await;
    pooled.open(child.thread());
    until_done(&child).await;
    wait_until(&main, "the second result was never held", |events| {
        events.contains(&held(2))
    })
    .await;
    assert_ne!(main.status(), ThreadStatus::Running);
    assert_eq!(prompts(&pooled, ThreadId::MAIN), ["Va"]);

    unreadable(false).await;
    main.send("Et ?".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(
        given[1].starts_with("2 sub-agent result(s) came"),
        "{given:?}"
    );
}

/// A late answer waiting for a turn's end is in the thread's stream: when Fronde stops before
/// it is given, the next start gives it to the agent, once, whether the stop left the turn
/// open or not; the start after gives nothing again.
#[tokio::test]
async fn a_late_answer_waiting_survives_a_restart() {
    for turn_closed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        {
            let (threads, pooled, requests) =
                open_woken_with(dir.path(), Limits::default(), |pooled| {
                    pooled.gate(ThreadId(2))
                })
                .await;
            let second = new_thread(&threads, StartedBy::User).await;
            second.send("Va".into()).await;
            pooled.until_held(ThreadId(2)).await;
            let id = requests
                .ask(late_ask(ThreadId(2), "thread:2", 1))
                .await
                .unwrap()
                .id();
            requests.answer(id, perso(), ALIX).await.unwrap();
            wait_until(&second, "the late answer was never logged", |events| {
                events.iter().any(
                    |event| matches!(event, Event::LateAnswer { request, .. } if *request == id),
                )
            })
            .await;
            assert!(!events(&second).contains(&user(PERSO)));
        }
        // Fronde stops: before the turn's end, or between its end and the late answer's message.
        if turn_closed {
            let db = fronde_db::open(dir.path()).await.unwrap();
            ConversationLog::open(&db, "thread:2")
                .await
                .unwrap()
                .append(Event::TurnEnded {
                    outcome: TurnOutcome::Done,
                })
                .await
                .unwrap();
        }
        let (threads, pooled, _requests) =
            open_woken_with(dir.path(), Limits::default(), |_| {}).await;
        // Opened at start for it, not when asked for.
        timeout(WAIT, async {
            while prompts(&pooled, ThreadId(2)).is_empty() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("thread 2 was not opened at start to give its late answer");
        let second = threads.assistant(ThreadId(2)).await.unwrap().unwrap();
        wait_until(&second, "the late answer was never given", |events| {
            events.contains(&user(PERSO))
        })
        .await;
        until_done(&second).await;
        let given = prompts(&pooled, ThreadId(2));
        assert_eq!(given.len(), 1, "{given:?}");
        assert_late_prompt(&given[0]);
        let shown = events(&second);
        assert_eq!(
            shown.contains(&Event::Notice {
                text: INTERRUPTED.into()
            }),
            !turn_closed,
            "{shown:?}"
        );
        drop((threads, second, pooled));

        let (threads, pooled, _requests) =
            open_woken_with(dir.path(), Limits::default(), |_| {}).await;
        let second = threads.assistant(ThreadId(2)).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_ne!(second.status(), ThreadStatus::Running);
        assert_eq!(events(&second), shown, "given once");
        assert!(prompts(&pooled, ThreadId(2)).is_empty());
    }
}

/// A late answer waiting for a turn's end is dropped when the owner archives the thread, and it
/// stays dropped: bringing the thread back, then a restart, gives it to no agent. The drop is
/// written in the stream at the archive, where the owner sees it, so it holds whether the
/// archived turn ended while Fronde ran or Fronde stopped first; and when Fronde stopped
/// between marking the thread archived and dropping the answer, bringing the thread back drops
/// it. The thread is never opened by hand while archived: Fronde does not open it either.
#[tokio::test]
async fn a_late_answer_dropped_by_an_archive_stays_dropped() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Stop {
        /// No stop: the archived turn ends, the thread is brought back, then Fronde restarts.
        AfterTheTurnEnded,
        /// Fronde stops after the archive, before the turn it cancels has ended.
        BeforeTheTurnEnded,
        /// Fronde stops after marking the thread archived, before dropping the answer.
        BeforeTheDrop,
    }
    for stop in [
        Stop::AfterTheTurnEnded,
        Stop::BeforeTheTurnEnded,
        Stop::BeforeTheDrop,
    ] {
        let dir = tempfile::tempdir().unwrap();
        {
            let (threads, pooled, requests) =
                open_woken_with(dir.path(), Limits::default(), |pooled| {
                    pooled.gate(ThreadId(2))
                })
                .await;
            let second = new_thread(&threads, StartedBy::User).await;
            second.send("Va".into()).await;
            pooled.until_held(ThreadId(2)).await;
            let id = requests
                .ask(late_ask(ThreadId(2), "thread:2", 1))
                .await
                .unwrap()
                .id();
            requests.answer(id, perso(), ALIX).await.unwrap();
            wait_until(&second, "the late answer was never logged", |events| {
                events.iter().any(
                    |event| matches!(event, Event::LateAnswer { request, .. } if *request == id),
                )
            })
            .await;
            if stop != Stop::BeforeTheDrop {
                threads.set_archived(ThreadId(2), true).await.unwrap();
                // Dropped at the archive, before the turn's end.
                assert!(
                    events(&second).contains(&Event::LateDropped { count: 1 }),
                    "{stop:?}: {:?}",
                    events(&second)
                );
            }
            if stop == Stop::AfterTheTurnEnded {
                pooled.open(ThreadId(2));
                wait_until(&second, "the archived turn never ended", |events| {
                    events
                        .iter()
                        .any(|event| matches!(event, Event::TurnEnded { .. }))
                })
                .await;
                until_done(&second).await;
                threads.set_archived(ThreadId(2), false).await.unwrap();
            }
        }
        if stop == Stop::BeforeTheDrop {
            use sea_orm::QueryFilter;
            let db = fronde_db::open(dir.path()).await.unwrap();
            fronde_entity::threads::Entity::update_many()
                .col_expr(
                    fronde_entity::threads::Column::ArchivedAt,
                    sea_orm::sea_query::Expr::value(chrono::Utc::now()),
                )
                .filter(sea_orm::ColumnTrait::eq(
                    &fronde_entity::threads::Column::Id,
                    2,
                ))
                .exec(&db)
                .await
                .unwrap();
        }
        if stop != Stop::AfterTheTurnEnded {
            // Fronde starts again, the thread archived and not open; the owner brings it back.
            let (threads, pooled, _requests) =
                open_woken_with(dir.path(), Limits::default(), |_| {}).await;
            threads.set_archived(ThreadId(2), false).await.unwrap();
            drop((threads, pooled));
        }
        let (threads, pooled, _requests) =
            open_woken_with(dir.path(), Limits::default(), |_| {}).await;
        let second = threads.assistant(ThreadId(2)).await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        until_done(&second).await;
        let shown = events(&second);
        assert!(!shown.contains(&user(PERSO)), "{stop:?}: {shown:?}");
        assert!(prompts(&pooled, ThreadId(2)).is_empty(), "{stop:?}");
        let dropped = Event::Notice {
            text: fronde_agent::assistant::LATE_DROPPED.into(),
        };
        let at = shown.iter().position(|event| *event == dropped);
        assert!(
            at.is_some_and(|at| shown[at - 1] == Event::LateDropped { count: 1 }),
            "{stop:?}: {shown:?}"
        );
        assert_eq!(
            shown.iter().filter(|event| **event == dropped).count(),
            1,
            "{stop:?}: {shown:?}"
        );
        drop((threads, second, pooled));
    }
}

/// A sub-agent under an archived thread gets no late answer, and its own thread says so: not
/// one waiting for the turn the archive stops, nor one that comes once it is idle, nor at the
/// next start one a stop left waiting in its stream.
#[tokio::test]
async fn a_sub_agent_under_an_archived_thread_gets_no_late_answer() {
    let dropped = Event::Notice {
        text: fronde_agent::assistant::LATE_DROPPED.into(),
    };
    // While its turn runs, then once idle.
    for idle in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (threads, pooled, requests) =
            open_woken_with(dir.path(), Limits::default(), |pooled| {
                pooled.gate(ThreadId(3))
            })
            .await;
        let parent = new_thread(&threads, StartedBy::User).await;
        let (child, _) = child_of(&threads, parent.thread(), "Mesure").await;
        assert_eq!(child.thread(), ThreadId(3));
        pooled.until_held(ThreadId(3)).await;
        if idle {
            pooled.open(ThreadId(3));
            until_done(&child).await;
        }
        let id = requests
            .ask(late_ask(ThreadId(3), "thread:3", 1))
            .await
            .unwrap()
            .id();
        if idle {
            threads.set_archived(parent.thread(), true).await.unwrap();
            requests.answer(id, perso(), ALIX).await.unwrap();
        } else {
            // Answered while its turn runs (a Stop would cancel the card): it waits for the
            // turn's end, which the archive stops.
            requests.answer(id, perso(), ALIX).await.unwrap();
            wait_until(&child, "the late answer was never logged", |events| {
                events
                    .iter()
                    .any(|event| matches!(event, Event::LateAnswer { .. }))
            })
            .await;
            threads.set_archived(parent.thread(), true).await.unwrap();
            assert!(
                events(&child).contains(&Event::LateDropped { count: 1 }),
                "{:?}",
                events(&child)
            );
        }
        wait_until(&child, "the drop was never shown", |events| {
            events.contains(&dropped)
        })
        .await;
        pooled.open(ThreadId(3));
        tokio::time::sleep(Duration::from_millis(100)).await;
        until_done(&child).await;
        let shown = events(&child);
        assert!(!shown.contains(&user(PERSO)), "idle {idle}: {shown:?}");
        let given = prompts(&pooled, ThreadId(3));
        assert_eq!(given.len(), 1, "idle {idle}: {given:?}");
        assert!(!given[0].contains(PERSO), "idle {idle}: {given:?}");
    }

    // Waiting in its stream when Fronde stopped, its parent archived meanwhile.
    let dir = tempfile::tempdir().unwrap();
    {
        let (threads, pooled, requests) =
            open_woken_with(dir.path(), Limits::default(), |pooled| {
                pooled.gate(ThreadId(3))
            })
            .await;
        let parent = new_thread(&threads, StartedBy::User).await;
        let (child, _) = child_of(&threads, parent.thread(), "Mesure").await;
        pooled.until_held(ThreadId(3)).await;
        let id = requests
            .ask(late_ask(ThreadId(3), "thread:3", 1))
            .await
            .unwrap()
            .id();
        requests.answer(id, perso(), ALIX).await.unwrap();
        wait_until(&child, "the late answer was never logged", |events| {
            events
                .iter()
                .any(|event| matches!(event, Event::LateAnswer { .. }))
        })
        .await;
    }
    {
        use sea_orm::QueryFilter;
        let db = fronde_db::open(dir.path()).await.unwrap();
        fronde_entity::threads::Entity::update_many()
            .col_expr(
                fronde_entity::threads::Column::ArchivedAt,
                sea_orm::sea_query::Expr::value(chrono::Utc::now()),
            )
            .filter(sea_orm::ColumnTrait::eq(
                &fronde_entity::threads::Column::Id,
                2,
            ))
            .exec(&db)
            .await
            .unwrap();
    }
    let (threads, pooled, _requests) = open_woken_with(dir.path(), Limits::default(), |_| {}).await;
    let child = threads.assistant(ThreadId(3)).await.unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    until_done(&child).await;
    let shown = events(&child);
    assert!(!shown.contains(&user(PERSO)), "{shown:?}");
    assert!(prompts(&pooled, ThreadId(3)).is_empty());
    assert!(
        shown.contains(&Event::LateDropped { count: 1 }) && shown.contains(&dropped),
        "{shown:?}"
    );
}

/// An answer that comes late to an archived thread's card goes to no agent, and the owner is
/// told so in the thread.
#[tokio::test]
async fn a_late_answer_to_an_archived_thread_is_dropped_visibly() {
    let dir = tempfile::tempdir().unwrap();
    let (threads, pooled, requests) = open_woken_with(dir.path(), Limits::default(), |_| {}).await;
    let second = new_thread(&threads, StartedBy::User).await;
    let id = requests
        .ask(late_ask(ThreadId(2), "thread:2", 1))
        .await
        .unwrap()
        .id();
    threads.set_archived(ThreadId(2), true).await.unwrap();
    requests.answer(id, perso(), ALIX).await.unwrap();
    let dropped = Event::Notice {
        text: fronde_agent::assistant::LATE_DROPPED.into(),
    };
    wait_until(&second, "the drop was never shown", |events| {
        events.contains(&dropped)
    })
    .await;
    let shown = events(&second);
    assert!(!shown.contains(&user(PERSO)), "{shown:?}");
    assert!(
        !shown
            .iter()
            .any(|event| matches!(event, Event::LateAnswer { .. })),
        "{shown:?}"
    );
    assert!(prompts(&pooled, ThreadId(2)).is_empty());
}

// The owner's reserve: background work stops at the line of a subscription window.

/// Pooled agents for every thread, with the requests set, on a spec reading its usage from
/// `book`, under `limits`.
async fn open_reserved(
    dir: &Path,
    limits: Limits,
    book: &Arc<UsageBook>,
) -> (Arc<Threads>, Arc<Pooled>, Arc<Requests>) {
    let spec = AgentSpec {
        usage: Some(book.clone()),
        ..spec()
    };
    let (threads, pooled) = open_pooled_spec(
        dir,
        spec,
        Budget {
            max_running: 3,
            limits,
            ..Budget::default()
        },
    )
    .await;
    let db = fronde_db::open(dir).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    *pooled.requests.lock().unwrap() = Some(requests.clone());
    (threads, pooled, requests)
}

/// When the windows read below reset: in two hours, to the minute.
fn resets_at() -> chrono::DateTime<chrono::Utc> {
    let at = chrono::Utc::now() + chrono::TimeDelta::hours(2);
    chrono::DateTime::from_timestamp(at.timestamp() / 60 * 60, 0).unwrap()
}

fn window(kind: WindowKind, used: Option<f64>, status: LimitStatus) -> Window {
    Window {
        kind,
        used,
        status: Some(status),
        resets_at: Some(resets_at()),
        as_of: chrono::Utc::now(),
        reset_since_reading: false,
    }
}

/// Records a reading of both guarded windows.
fn read(book: &UsageBook, session: f64, weekly: f64) {
    book.record(
        "claude",
        vec![
            window(WindowKind::Session, Some(session), LimitStatus::Allowed),
            window(WindowKind::Weekly, Some(weekly), LimitStatus::Allowed),
        ],
    );
}

fn task(text: &str) -> ChildTask {
    ChildTask {
        task: text.into(),
        title: Some("Mesurer".into()),
        ..ChildTask::default()
    }
}

fn delegation(error: anyhow::Error) -> Delegation {
    error
        .downcast::<Delegation>()
        .unwrap_or_else(|error| panic!("not a refusal: {error:#}"))
}

/// Past the line of either window, `threads_start` is refused, the refusal naming the window,
/// its use, the setting and the reset time; nothing is started.
#[tokio::test]
async fn reserve_refuses_start_past_the_line() {
    let reset = resets_at().format("%Y-%m-%d %H:%M UTC").to_string();
    for (session, weekly, kind, used, name) in [
        (0.72, 0.10, WindowKind::Session, 72, "5-hour window"),
        (0.20, 0.85, WindowKind::Weekly, 85, "weekly window"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let book = UsageBook::in_memory();
        read(&book, session, weekly);
        let (threads, pooled, _requests) =
            open_reserved(dir.path(), Limits::default(), &book).await;
        let refused = delegation(
            threads
                .start_child(ThreadId::MAIN, None, task("Mesure la porte"))
                .await
                .unwrap_err(),
        );
        assert_eq!(
            refused,
            Delegation::Reserve {
                window: kind,
                used: Some(used),
                status: Some(LimitStatus::Allowed),
                reserve: 30,
                resets_at: Some(resets_at()),
            }
        );
        assert_eq!(
            refused.to_string(),
            format!(
                "the owner's reserve of the {name} is reached ({used} % used, 30 % kept for the \
                 owner, the setting [threads] reserve); it resets at {reset}; sub-agents cannot \
                 start or get messages on this account until then: do the task yourself, tell the \
                 user, or start it on another account of the provider (see `accounts` in threads_list)"
            )
        );
        assert_eq!(threads.summaries().await.unwrap().len(), 1, "none started");
        assert!(pooled.threads().is_empty());
    }
}

/// Past the line, `threads_send` to a sub-agent is refused alike; below it, it goes.
#[tokio::test]
async fn reserve_refuses_send_past_the_line() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    read(&book, 0.1, 0.1);
    let (threads, _pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    let main = threads.main();
    until_done(&main).await;
    book.record(
        "claude",
        vec![window(
            WindowKind::Session,
            Some(0.71),
            LimitStatus::Warning,
        )],
    );
    let refused = delegation(
        threads
            .send_child(
                ThreadId::MAIN,
                None,
                child.thread(),
                "Et la fenêtre ?".into(),
            )
            .await
            .unwrap_err(),
    );
    assert!(
        matches!(
            &refused,
            Delegation::Reserve {
                window: WindowKind::Session,
                used: Some(71),
                ..
            }
        ),
        "{refused:?}"
    );
    assert!(
        refused.to_string().contains("[threads] reserve"),
        "{refused}"
    );
    assert_eq!(
        events(&child)
            .iter()
            .filter(|event| matches!(event, Event::User { .. }))
            .count(),
        1,
        "nothing sent"
    );
    // A rejected window without a percentage refuses too, and says so.
    book.record(
        "claude",
        vec![Window {
            used: None,
            resets_at: Some(resets_at() + chrono::TimeDelta::hours(1)),
            ..window(WindowKind::Weekly, None, LimitStatus::Rejected)
        }],
    );
    let refused = delegation(
        threads
            .send_child(
                ThreadId::MAIN,
                None,
                child.thread(),
                "Et la fenêtre ?".into(),
            )
            .await
            .unwrap_err(),
    );
    assert!(
        refused.to_string().starts_with(
            "the owner's reserve of the weekly window is reached (its limit reached, 30 % kept"
        ),
        "{refused}"
    );
}

/// The daily counts are the safety net only: with no reading, the sub-agent past
/// `children_per_day` is refused; with a reading below the line, it starts.
#[tokio::test]
async fn counts_apply_only_without_a_reading() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let limits = Limits {
        children_per_day: 1,
        child_turns_per_day: 1,
        ..Limits::default()
    };
    let (threads, _pooled, _requests) = open_reserved(dir.path(), limits, &book).await;
    let (first, _) = child_of(&threads, ThreadId::MAIN, "Un").await;
    until_done(&first).await;
    let refused = delegation(
        threads
            .start_child(ThreadId::MAIN, None, task("Deux"))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused, Delegation::TooManyToday { limit: 1 });
    let refused = delegation(
        threads
            .send_child(ThreadId::MAIN, None, first.thread(), "Encore".into())
            .await
            .unwrap_err(),
    );
    assert_eq!(refused, Delegation::TooManyTurnsToday { limit: 1 });
    // A reading with only the 5-hour window decides nothing either.
    book.record(
        "claude",
        vec![window(WindowKind::Session, Some(0.1), LimitStatus::Allowed)],
    );
    assert!(matches!(
        threads.start_child(ThreadId::MAIN, None, task("Deux")).await,
        Err(error) if error.downcast_ref() == Some(&Delegation::TooManyToday { limit: 1 })
    ));
    // Both windows below the line: the reading decides, the counts do not apply.
    read(&book, 0.1, 0.1);
    assert!(matches!(
        threads.background("claude"),
        fronde_agent::threads::Background::Allowed { .. }
    ));
    let (second, _) = child_of(&threads, ThreadId::MAIN, "Deux").await;
    until_done(&second).await;
    threads
        .send_child(ThreadId::MAIN, None, first.thread(), "Encore".into())
        .await
        .unwrap();
    until_done(&first).await;
}

/// A window reset since its reading ends the pause: what was used since is not known, so the
/// daily counts decide again.
#[tokio::test]
async fn reset_time_ends_the_pause() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let past = chrono::Utc::now() - chrono::TimeDelta::minutes(1);
    book.record(
        "claude",
        vec![
            Window {
                resets_at: Some(past),
                ..window(WindowKind::Session, Some(0.95), LimitStatus::Rejected)
            },
            window(WindowKind::Weekly, Some(0.1), LimitStatus::Allowed),
        ],
    );
    let (threads, _pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    assert_eq!(
        threads.background("claude"),
        fronde_agent::threads::Background::Unknown
    );
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
}

/// `reserve = "0%"`: a reading past any line pauses nothing, and the counts decide.
#[tokio::test]
async fn reserve_zero_is_off() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    read(&book, 1.0, 1.0);
    let limits = Limits {
        reserve: 0,
        children_per_day: 1,
        ..Limits::default()
    };
    let (threads, _pooled, _requests) = open_reserved(dir.path(), limits, &book).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Un").await;
    until_done(&child).await;
    let refused = delegation(
        threads
            .start_child(ThreadId::MAIN, None, task("Deux"))
            .await
            .unwrap_err(),
    );
    assert_eq!(refused, Delegation::TooManyToday { limit: 1 });
}

fn reserve_held(count: u32, window: WindowKind, used: Option<u8>) -> Event {
    Event::WakesHeld {
        count,
        returned: false,
        reason: HoldReason::Reserve { window, used },
    }
}

/// A sub-agent's result that comes once the line is passed wakes nothing: it is held, the
/// thread says why, and the owner's next message, which runs past the reserve, carries it.
#[tokio::test]
async fn reserve_holds_wakes() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let (threads, pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    pooled.gate(ThreadId(2));
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    pooled.until_held(child.thread()).await;
    read(&book, 0.72, 0.1);
    pooled.open(child.thread());
    until_done(&child).await;
    let main = threads.main();
    let held = reserve_held(1, WindowKind::Session, Some(72));
    wait_until(&main, "the result was never held", |events| {
        events.contains(&held)
    })
    .await;
    assert_eq!(
        events(&main),
        [child_ended(child.thread().0, ANSWER), held.clone()]
    );
    assert_ne!(main.status(), ThreadStatus::Running);
    assert!(prompts(&pooled, ThreadId::MAIN).is_empty(), "not woken");

    main.send("Et alors ?".into()).await;
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(
        given[0].starts_with("1 sub-agent result(s) came"),
        "{given:?}"
    );
    assert!(given[0].contains(&format!("\n{ANSWER}\n")), "{given:?}");
    assert!(given[0].ends_with("The message:\nEt alors ?"), "{given:?}");
    assert_eq!(woken_count(&events(&main)), 0);
}

/// The line is each account's: another account past its own holds none of this thread's
/// results, which wake it as usual.
#[tokio::test]
async fn another_accounts_reserve_holds_no_wake() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let (threads, pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    pooled.gate(ThreadId(2));
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    pooled.until_held(child.thread()).await;
    read(&book, 0.1, 0.1);
    book.record(
        "marie",
        vec![
            window(WindowKind::Session, Some(0.95), LimitStatus::Rejected),
            window(WindowKind::Weekly, Some(0.95), LimitStatus::Allowed),
        ],
    );
    pooled.open(child.thread());
    until_done(&child).await;
    let main = threads.main();
    wait_until(&main, "the parent was never woken", |events| {
        woken_count(events) == 1
    })
    .await;
    assert!(
        !events(&main)
            .iter()
            .any(|event| matches!(event, Event::WakesHeld { .. })),
        "{:?}",
        events(&main)
    );
}

/// A result waiting for the parent's turn is held at that turn's end once the line is passed.
#[tokio::test]
async fn reserve_holds_wakes_at_a_turns_end() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let (threads, pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    pooled.gate(ThreadId::MAIN);
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    wait_until(&main, "the result never came", |events| {
        children_ended(events) == 1
    })
    .await;
    book.record(
        "claude",
        vec![window(WindowKind::Weekly, None, LimitStatus::Warning)],
    );
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        matches!(
            &shown[shown.len() - 2..],
            [held, Event::TurnEnded { outcome: TurnOutcome::Done }]
                if *held == reserve_held(1, WindowKind::Weekly, None)
        ),
        "{shown:?}"
    );
    assert_eq!(woken_count(&shown), 0);
    assert_eq!(prompts(&pooled, ThreadId::MAIN).len(), 1, "Va only");
}

/// The owner's own turn always runs, whatever the reading says: the message reaches the agent
/// with a window rejected.
#[tokio::test]
async fn owner_turn_runs_past_the_reserve() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    book.record(
        "claude",
        vec![
            window(WindowKind::Session, Some(1.0), LimitStatus::Rejected),
            window(WindowKind::Weekly, Some(1.0), LimitStatus::Rejected),
        ],
    );
    let (threads, pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    assert!(matches!(
        threads.background("claude"),
        fronde_agent::threads::Background::Paused(_)
    ));
    let other = new_thread(&threads, StartedBy::User).await;
    for assistant in [threads.main(), other] {
        assistant.send("Salut".into()).await;
        until_done(&assistant).await;
        assert_eq!(
            prompts(&pooled, assistant.thread()),
            ["Salut"],
            "thread {}",
            assistant.thread()
        );
    }
}

/// A wake a stop left before its prompt is held at the next start when the line is passed; the
/// hold survives a further restart without a reading, and the owner's next message carries it.
#[tokio::test]
async fn reserve_hold_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (connector, _) = fake_connector(FakeScript::default());
        let threads = open(dir.path(), connector).await;
        let child = threads
            .create(
                StartedBy::Thread(ThreadId::MAIN),
                Some(ThreadId::MAIN),
                "Mesurer",
            )
            .await
            .unwrap();
        threads
            .main()
            .log()
            .append(child_ended(child.id.0, "83 cm"))
            .await
            .unwrap();
    }
    let book = UsageBook::in_memory();
    read(&book, 0.1, 0.9);
    let held = reserve_held(1, WindowKind::Weekly, Some(90));
    {
        let (threads, pooled, _requests) =
            open_reserved(dir.path(), Limits::default(), &book).await;
        let main = threads.main();
        assert_ne!(main.status(), ThreadStatus::Running);
        assert_eq!(events(&main), [child_ended(2, "83 cm"), held.clone()]);
        assert!(prompts(&pooled, ThreadId::MAIN).is_empty());
    }
    // Restarted without any reading: the result stays held for the owner's message.
    let (threads, pooled, _requests) =
        open_reserved(dir.path(), Limits::default(), &UsageBook::in_memory()).await;
    let main = threads.main();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_ne!(main.status(), ThreadStatus::Running);
    assert_eq!(events(&main), [child_ended(2, "83 cm"), held]);
    main.send("Et ?".into()).await;
    until_done(&main).await;
    let given = prompts(&pooled, ThreadId::MAIN);
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(given[0].contains("\n83 cm\n"), "{given:?}");
    assert!(given[0].ends_with("The message:\nEt ?"), "{given:?}");
}

/// A hold is named after what caused it: the owner's Stop says so even past the reserve, and
/// the reserve only when it alone holds.
#[tokio::test]
async fn the_hold_names_its_cause() {
    let dir = tempfile::tempdir().unwrap();
    let book = UsageBook::in_memory();
    let (threads, pooled, _requests) = open_reserved(dir.path(), Limits::default(), &book).await;
    pooled.gate(ThreadId::MAIN);
    let main = threads.main();
    main.send("Va".into()).await;
    pooled.until_held(ThreadId::MAIN).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Mesure la porte").await;
    until_done(&child).await;
    wait_until(&main, "the result never came", |events| {
        children_ended(events) == 1
    })
    .await;
    read(&book, 0.9, 0.1);
    main.cancel().await;
    pooled.open(ThreadId::MAIN);
    until_done(&main).await;
    let shown = events(&main);
    assert!(
        shown.contains(&Event::WakesHeld {
            count: 1,
            returned: false,
            reason: HoldReason::Stopped,
        }),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|event| matches!(
            event,
            Event::WakesHeld {
                reason: HoldReason::Reserve { .. },
                ..
            }
        )),
        "{shown:?}"
    );
}

/// The account's token is read again at each start of an agent: a token rotated between two
/// starts signs the second in, the first never read again.
#[tokio::test]
async fn the_token_is_read_again_at_each_start() {
    let dir = tempfile::tempdir().unwrap();
    let current: Arc<Mutex<&'static str>> = Arc::new(Mutex::new("first-token-of-marie"));
    let read: Arc<Mutex<Vec<String>>> = Arc::default();
    let connector: Connector = Arc::new({
        let read = read.clone();
        move |spec: &AgentSpec, resume, events| {
            let (spec, read) = (spec.clone(), read.clone());
            Box::pin(async move {
                let token = spec.oauth_token.as_ref().expect("the account's token")().await?;
                read.lock().unwrap().push(token.expose_secret().to_owned());
                let (transport, _handle) = fake_agent(FakeScript::default());
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    let mut accounts = Accounts::default();
    accounts.insert(Binding {
        account: "marie".into(),
        provider: "claude".into(),
        token: Some(fronde_agent::acp::oauth_token({
            let current = current.clone();
            move || {
                let value = *current.lock().unwrap();
                async move { Ok(secrecy::SecretString::from(value)) }
            }
        })),
    });
    accounts.set_default("claude", "marie");
    let db = fronde_db::open(dir.path()).await.unwrap();
    let threads = Threads::open_accounts(
        db,
        dir.path(),
        spec(),
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    let hers = threads
        .create(StartedBy::User, None, "Une autre")
        .await
        .unwrap()
        .id;
    let assistant = threads.assistant(hers).await.unwrap().unwrap();
    assistant.send("Salut".into()).await;
    wait_for_turns(&assistant, 1).await;
    until_done(&assistant).await;
    assert!(assistant.stop_agent().await, "its agent was not running");
    *current.lock().unwrap() = "second-token-of-marie";
    assistant.send("Encore".into()).await;
    wait_for_turns(&assistant, 2).await;
    assert_eq!(
        *read.lock().unwrap(),
        ["first-token-of-marie", "second-token-of-marie"]
    );
}

/// An account of `provider`, without a token.
fn binding(account: &str, provider: &str) -> Binding {
    Binding {
        account: account.into(),
        provider: provider.into(),
        token: None,
    }
}

/// The one lookup from a thread to its account: its pick while it is configured on the
/// thread's provider, else that provider's default, named or the only one.
#[test]
fn for_thread_follows_the_pick_else_the_default() {
    let mut accounts = Accounts::default();
    accounts.insert(binding("alix", "claude"));
    accounts.insert(binding("work", "claude"));
    accounts.insert(binding("elsewhere", "other"));
    accounts.set_default("claude", "alix");
    let account = |provider: &str, chosen: Option<&str>| {
        accounts
            .for_thread(provider, chosen)
            .map(|binding| binding.account.clone())
    };
    assert_eq!(account("claude", None).as_deref(), Some("alix"));
    assert_eq!(account("other", None).as_deref(), Some("elsewhere"));
    assert_eq!(account("codex", None), None);
    assert_eq!(account("claude", Some("work")).as_deref(), Some("work"));
    // A pick no longer configured, or of another provider, runs on the default.
    assert_eq!(account("claude", Some("nope")).as_deref(), Some("alix"));
    assert_eq!(
        account("claude", Some("elsewhere")).as_deref(),
        Some("alix")
    );
    assert_eq!(accounts.names(), ["alix", "elsewhere", "work"]);
}

fn team_choice(model: &str) -> Vec<fronde_protocol::team::ModelChoice> {
    vec![fronde_protocol::team::ModelChoice {
        provider: "claude".into(),
        model: model.into(),
        model_prefix: None,
    }]
}

#[tokio::test]
async fn team_routes_using_headroom_and_active_turns() {
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let book = UsageBook::in_memory();
    let mut accounts = Accounts::default();
    for (account, use_fraction) in [("default", 0.7), ("less", 0.4), ("more", 0.2)] {
        book.record(
            account,
            vec![
                window(
                    WindowKind::Session,
                    Some(use_fraction),
                    LimitStatus::Allowed,
                ),
                window(WindowKind::Weekly, Some(0.1), LimitStatus::Allowed),
            ],
        );
        accounts.insert(Binding {
            account: account.into(),
            provider: "claude".into(),
            token: None,
        });
    }
    accounts.set_default("claude", "default");
    let gate = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let connector: Connector = Arc::new({
        let (gate, paused) = (gate.clone(), paused.clone());
        move |spec, resume, events| {
            let (spec, gate, paused) = (spec.clone(), gate.clone(), paused.clone());
            Box::pin(async move {
                let (transport, _) = fake_agent(FakeScript {
                    models: true,
                    updates: vec![text_chunk("Task result.")],
                    pause: (spec.thread != ThreadId::MAIN).then_some((0, gate)),
                    paused: Some(paused),
                    ..Default::default()
                });
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    let threads = Threads::open_accounts_with_team(
        database,
        directory.path(),
        AgentSpec {
            usage: Some(book),
            ..spec()
        },
        connector,
        accounts,
        Budget::default(),
        TeamPolicy {
            lookup: vec![
                team_choice("model-not-offered"),
                team_choice(FAKE_MODELS[0]),
            ],
            escalate: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let main = threads.main();
    main.send("Load the model catalog".into()).await;
    wait_for_turns(&main, 1).await;
    let child = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                kind: Some(TaskKind::Lookup),
                ..task("Look up the answer")
            },
        )
        .await
        .unwrap();
    assert_eq!(child.row.account.as_deref(), Some("more"));
    assert_eq!(child.row.model.as_deref(), Some(FAKE_MODELS[0]));
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let second = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                kind: Some(TaskKind::Lookup),
                ..task("Look up a second answer")
            },
        )
        .await
        .unwrap();
    assert_eq!(second.row.account.as_deref(), Some("less"));
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    // The routed turns are in the counts that the routes read.
    let running: Vec<_> = threads
        .loads()
        .into_iter()
        .map(|load| (load.activity.account, load.activity.running))
        .collect();
    assert_eq!(
        running,
        [("default", 0), ("less", 1), ("more", 1)].map(|(name, count)| (name.into(), count))
    );
    gate.notify_waiters();
    let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
    assert!(
        wait_for_turns(&assistant, 1)
            .await
            .contains(&Event::TurnEnded {
                outcome: TurnOutcome::Done
            })
    );
}

#[tokio::test]
async fn team_escalates_after_two_rejections_and_delivers_one_result() {
    use agent_client_protocol::v1::schema::{SessionUpdate, ToolCall, ToolCallStatus};
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let workspace = fronde_agent::threads::thread_dirs(directory.path(), ThreadId(2)).work;
    let connector: Connector = Arc::new(move |spec, resume, events| {
        let (spec, workspace) = (spec.clone(), workspace.clone());
        Box::pin(async move {
            let file = workspace.join("result.txt");
            let answer = match spec.thread.0 {
                2 => {
                    std::fs::write(&file, "first")?;
                    "Initial result."
                }
                3 => {
                    assert_eq!(spec.cwd, workspace);
                    assert!(spec.read_only_workspace);
                    assert_eq!(std::fs::read_to_string(&file)?, "first");
                    "REJECT\nThe result is incomplete."
                }
                4 => {
                    assert_eq!(spec.cwd, workspace);
                    assert!(!spec.read_only_workspace);
                    std::fs::write(&file, "second")?;
                    "Second result."
                }
                5 => {
                    assert_eq!(spec.cwd, workspace);
                    assert!(spec.read_only_workspace);
                    assert_eq!(std::fs::read_to_string(&file)?, "second");
                    "REJECT\nOne more fix is needed."
                }
                6 => {
                    assert_eq!(spec.cwd, workspace);
                    std::fs::write(&file, "revised")?;
                    "Revised result."
                }
                7 => {
                    assert_eq!(spec.cwd, workspace);
                    assert!(spec.read_only_workspace);
                    assert_eq!(std::fs::read_to_string(&file)?, "revised");
                    "**PASS**\nThe result is complete."
                }
                _ => "Parent response.",
            };
            let updates = if spec.thread == ThreadId(7) {
                vec![
                    text_chunk("I will inspect the result."),
                    SessionUpdate::ToolCall(
                        ToolCall::new("inspect", "Read the result")
                            .status(ToolCallStatus::Completed),
                    ),
                    text_chunk(answer),
                ]
            } else if spec.thread == ThreadId(6) {
                vec![text_chunk(&format!(
                    "{answer} {}",
                    "a".repeat(fronde_protocol::MAX_ANSWER)
                ))]
            } else {
                vec![text_chunk(answer)]
            };
            let (transport, _) = fake_agent(FakeScript {
                models: true,
                updates,
                ..Default::default()
            });
            AgentClient::connect(transport, &spec, resume, events).await
        })
    });
    let mut accounts = Accounts::default();
    accounts.insert(Binding {
        account: "claude".into(),
        provider: "claude".into(),
        token: None,
    });
    let ladder = vec![team_choice(FAKE_MODELS[0]), team_choice(FAKE_MODELS[1])];
    let threads = Threads::open_accounts_with_team(
        database.clone(),
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget {
            max_running: 2,
            limits: Limits {
                children_running: 1,
                children_kept: 1,
                ..Default::default()
            },
            ..Default::default()
        },
        TeamPolicy {
            implement: ladder,
            review: vec![
                team_choice(FAKE_MODELS[0]),
                team_choice(FAKE_MODELS[1]),
                team_choice(FAKE_MODELS[2]),
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let requests = Requests::open(database, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let child = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                kind: Some(TaskKind::Implement),
                ..task("Write the result")
            },
        )
        .await
        .unwrap();
    let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
    let child_events = wait_for_turns(&assistant, 1).await;
    let report = child_events
        .iter()
        .find_map(|event| match event {
            Event::TeamResult {
                text,
                reviewed: true,
                ..
            } => Some(text),
            _ => None,
        })
        .expect("the review passed");
    assert_eq!(report.matches("Review rejected").count(), 2);

    assert!(child_events.contains(&Event::TurnEnded {
        outcome: TurnOutcome::Done
    }));
    let parent_events = wait_for_turns(&threads.main(), 1).await;
    let results: Vec<_> = parent_events
        .iter()
        .filter_map(|event| match event {
            Event::ChildEnded {
                thread, summary, ..
            } => Some((*thread, summary)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 1, "{parent_events:#?}");
    assert_eq!(results[0].0, child.row.id);
    assert!(results[0].1.starts_with("Review passed.\n"));
    assert_eq!(results[0].1.chars().count(), fronde_protocol::MAX_ANSWER);
    assert!(results[0].1.contains("Revised result."));
    for (id, model) in [
        (3, FAKE_MODELS[1]),
        (4, FAKE_MODELS[0]),
        (5, FAKE_MODELS[1]),
        (6, FAKE_MODELS[1]),
        (7, FAKE_MODELS[2]),
    ] {
        let row = threads.existing(ThreadId(id)).await.unwrap();
        assert_eq!(row.model.as_deref(), Some(model));
        assert!(row.archived_at.is_some());
        let follow_up = threads.assistant(row.id).await.unwrap().unwrap();
        assert!(
            follow_up
                .try_send("Reopen the workspace".into(), None)
                .await
                .is_err()
        );
    }
    // A follow-up's folder is its original task's, which the file viewer then shows.
    for (id, folder) in [(1, "agent"), (2, "threads/2/work"), (3, "threads/2/work")] {
        let (data, below) = threads.working_folder(ThreadId(id)).await.unwrap().unwrap();
        assert_eq!((data.as_path(), below), (directory.path(), folder.into()));
    }
    assert_eq!(threads.working_folder(ThreadId(99)).await.unwrap(), None);
}

#[tokio::test]
async fn team_retries_a_failed_turn_on_the_next_ladder_step() {
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let connector: Connector = Arc::new(move |spec, resume, events| {
        let spec = spec.clone();
        Box::pin(async move {
            let (transport, _) = fake_agent(FakeScript {
                models: true,
                fail_prompt: spec.thread == ThreadId(2),
                updates: vec![text_chunk("Task result.")],
                ..Default::default()
            });
            AgentClient::connect(transport, &spec, resume, events).await
        })
    });
    let mut accounts = Accounts::default();
    accounts.insert(Binding {
        account: "claude".into(),
        provider: "claude".into(),
        token: None,
    });
    let threads = Threads::open_accounts_with_team(
        database,
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget::default(),
        TeamPolicy {
            lookup: vec![team_choice(FAKE_MODELS[0]), team_choice(FAKE_MODELS[1])],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let child = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                kind: Some(TaskKind::Lookup),
                ..task("Look up the answer")
            },
        )
        .await
        .unwrap();
    let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
    let child_events = wait_for_turns(&assistant, 1).await;
    assert!(child_events.contains(&Event::TurnEnded {
        outcome: TurnOutcome::Done
    }));
    assert!(child_events.iter().any(|event| matches!(event, Event::TeamResult { text, reviewed: false, .. } if text.starts_with("Not reviewed.\n") && text.contains("Task result."))));
    let retry = threads.existing(ThreadId(3)).await.unwrap();
    assert_eq!(retry.model.as_deref(), Some(FAKE_MODELS[1]));
}

#[tokio::test]
async fn team_wait_reports_the_review_card_and_cancellation_stops_the_review() {
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let parent_gate = Arc::new(Notify::new());
    let parent_paused = Arc::new(tokio::sync::Semaphore::new(0));
    let connector: Connector = Arc::new({
        let (parent_gate, parent_paused) = (parent_gate.clone(), parent_paused.clone());
        move |spec, resume, events| {
            let spec = spec.clone();
            let (parent_gate, parent_paused) = (parent_gate.clone(), parent_paused.clone());
            Box::pin(async move {
                let mut script = FakeScript {
                    models: true,
                    updates: vec![text_chunk("Task result.")],
                    ..Default::default()
                };
                match spec.thread.0 {
                    1 => {
                        script.pause = Some((0, parent_gate));
                        script.paused = Some(parent_paused);
                    }
                    2 => std::fs::write(spec.cwd.join("result.txt"), "first")?,
                    3 => script.ask_permission = true,
                    _ => panic!("unexpected team follow-up {}", spec.thread),
                }
                let (transport, _) = fake_agent(script);
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    let mut accounts = Accounts::default();
    accounts.insert(binding("claude", "claude"));
    let threads = Threads::open_accounts_with_team(
        database.clone(),
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget {
            max_running: 2,
            ..Default::default()
        },
        TeamPolicy {
            implement: vec![team_choice(FAKE_MODELS[0])],
            review: vec![team_choice(FAKE_MODELS[1])],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let requests = Requests::open(database, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let main = threads.main();
    main.send("Delegate a task".into()).await;
    timeout(WAIT, parent_paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let turn = main.current_turn().await;
    let child = threads
        .start_child(
            main.thread(),
            turn,
            ChildTask {
                kind: Some(TaskKind::Implement),
                ..task("Write the result")
            },
        )
        .await
        .unwrap();
    assert_eq!(
        threads
            .wait_child(
                main.thread(),
                turn,
                child.row.id,
                child.seq,
                WAIT,
                &CancellationToken::new(),
            )
            .await
            .unwrap(),
        ChildEnd::WaitingForUser
    );
    assert!(
        threads
            .cancel_child(main.thread(), child.row.id, None)
            .await
            .unwrap()
    );
    for id in [child.row.id, ThreadId(3)] {
        let assistant = threads.assistant(id).await.unwrap().unwrap();
        let entries = wait_for_turns(&assistant, 1).await;
        assert!(entries.contains(&Event::TurnEnded {
            outcome: TurnOutcome::Cancelled
        }));
        assert!(
            !entries
                .iter()
                .any(|event| matches!(event, Event::TeamResult { .. }))
        );
    }
    parent_gate.notify_one();
    assert!(
        !wait_for_turns(&main, 1)
            .await
            .iter()
            .any(|event| matches!(event, Event::ChildEnded { .. }))
    );
}

#[tokio::test]
async fn team_retries_a_usage_limited_single_step_on_another_account() {
    use fronde_agent::fake::rate_limit_error;
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    for kind in [TaskKind::Lookup, TaskKind::Hard] {
        let directory = tempfile::tempdir().unwrap();
        let database = fronde_db::open(directory.path()).await.unwrap();
        let connector: Connector = Arc::new(|spec, resume, events| {
            let spec = spec.clone();
            Box::pin(async move {
                let (transport, _) = fake_agent(FakeScript {
                    models: true,
                    fail_prompt_data: (spec.thread == ThreadId(2))
                        .then(|| rate_limit_error(serde_json::Value::Null)),
                    updates: vec![text_chunk("Task result.")],
                    ..Default::default()
                });
                AgentClient::connect(transport, &spec, resume, events).await
            })
        });
        let mut accounts = Accounts::default();
        accounts.insert(binding("first", "claude"));
        accounts.insert(binding("second", "claude"));
        accounts.set_default("claude", "first");
        let threads = Threads::open_accounts_with_team(
            database,
            directory.path(),
            spec(),
            connector,
            accounts,
            Budget::default(),
            TeamPolicy {
                lookup: vec![team_choice(FAKE_MODELS[0])],
                hard: vec![team_choice(FAKE_MODELS[1])],
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let child = threads
            .start_child(
                ThreadId::MAIN,
                None,
                ChildTask {
                    kind: Some(kind),
                    ..task("Complete the task")
                },
            )
            .await
            .unwrap();
        assert_eq!(child.row.account.as_deref(), Some("first"));
        let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
        assert!(
            wait_for_turns(&assistant, 1)
                .await
                .contains(&Event::TurnEnded {
                    outcome: TurnOutcome::Done
                })
        );
        let retry = threads.existing(ThreadId(3)).await.unwrap();
        assert_eq!(retry.model, child.row.model);
        assert_eq!(retry.account.as_deref(), Some("second"));
        assert!(retry.archived_at.is_some());
    }
}

#[tokio::test]
async fn team_archiving_the_parent_cancels_and_archives_the_retry() {
    use fronde_protocol::team::{TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let connector: Connector = Arc::new(|spec, resume, events| {
        let spec = spec.clone();
        Box::pin(async move {
            let (transport, _) = fake_agent(FakeScript {
                models: true,
                fail_prompt: spec.thread == ThreadId(3),
                ask_permission: spec.thread == ThreadId(4),
                ..Default::default()
            });
            AgentClient::connect(transport, &spec, resume, events).await
        })
    });
    let mut accounts = Accounts::default();
    accounts.insert(binding("claude", "claude"));
    let threads = Threads::open_accounts_with_team(
        database.clone(),
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget::default(),
        TeamPolicy {
            lookup: vec![team_choice(FAKE_MODELS[0]), team_choice(FAKE_MODELS[1])],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let requests = Requests::open(database, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    let parent = threads
        .create(StartedBy::User, None, "Parent")
        .await
        .unwrap();
    let child = threads
        .start_child(
            parent.id,
            None,
            ChildTask {
                kind: Some(TaskKind::Lookup),
                ..task("Complete the task")
            },
        )
        .await
        .unwrap();
    let original = threads.assistant(child.row.id).await.unwrap().unwrap();
    wait_until(&original, "retry starts", |events| {
        events.iter().any(|event| {
            matches!(
                event,
                Event::TeamFollowUp {
                    thread: ThreadId(4)
                }
            )
        })
    })
    .await;
    let retry = threads.assistant(ThreadId(4)).await.unwrap().unwrap();
    wait_until(&retry, "retry requests permission", |events| {
        events
            .iter()
            .any(|event| matches!(event, Event::Request { .. }))
    })
    .await;
    timeout(WAIT, threads.set_archived(parent.id, true))
        .await
        .unwrap()
        .unwrap();
    for assistant in [&original, &retry] {
        let events = wait_for_turns(assistant, 1).await;
        assert!(events.contains(&Event::TurnEnded {
            outcome: TurnOutcome::Cancelled
        }));
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::TeamResult { .. }))
        );
    }
    assert!(
        threads
            .existing(retry.thread())
            .await
            .unwrap()
            .archived_at
            .is_some()
    );
    let parent = threads.assistant(parent.id).await.unwrap().unwrap();
    assert!(
        !events(&parent)
            .iter()
            .any(|event| matches!(event, Event::ChildEnded { .. }))
    );
}

#[tokio::test]
async fn proposal_review_follows_a_delegated_task_in_its_session() {
    let directory = tempfile::tempdir().unwrap();
    let limits = Limits {
        proposal_review_tool_calls: 8,
        ..Limits::default()
    };
    let (threads, pooled, _requests) =
        open_reserved(directory.path(), limits, &UsageBook::in_memory()).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Measure").await;
    let log = wait_for_turns(&child, 2).await;
    until_done(&child).await;
    assert_eq!(pooled.handles(child.thread()).len(), 1);
    let prompts = prompts(&pooled, child.thread());
    assert_eq!(prompts.len(), 2);
    assert!(prompts[1].contains("skill_propose or memory_propose"));
    assert_eq!(
        log.iter()
            .filter(|event| matches!(event, Event::ProposalReview))
            .count(),
        1
    );
    until_done(&threads.main()).await;
    assert_eq!(
        events(&threads.main())
            .iter()
            .filter(|event| matches!(event, Event::ChildEnded { .. }))
            .count(),
        1
    );
}

#[tokio::test]
async fn proposal_review_skips_delegated_task_when_threshold_is_zero() {
    let directory = tempfile::tempdir().unwrap();
    let limits = Limits {
        proposal_review_tool_calls: 0,
        ..Limits::default()
    };
    let (threads, pooled, _requests) =
        open_reserved(directory.path(), limits, &UsageBook::in_memory()).await;
    let (child, _) = child_of(&threads, ThreadId::MAIN, "Measure").await;
    let log = wait_for_turns(&child, 1).await;
    until_done(&child).await;
    until_done(&threads.main()).await;
    assert_eq!(prompts(&pooled, child.thread()).len(), 1);
    assert!(
        !log.iter()
            .any(|event| matches!(event, Event::ProposalReview))
    );
}

#[tokio::test]
async fn team_routes_never_pick_an_owner_only_provider() {
    use fronde_agent::provider::Provider;
    use fronde_protocol::team::{ModelChoice, TaskKind, TeamPolicy};

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let mut accounts = Accounts::default();
    for (provider, account) in [(&Provider::AGY, "google"), (&Provider::CLAUDE, "claude")] {
        accounts.add_provider(provider, vec![provider.id.to_owned()]);
        accounts.insert(binding(account, provider.id));
    }
    let (connector, _) = fake_connector(FakeScript {
        models: true,
        ..Default::default()
    });
    let antigravity = ModelChoice {
        provider: "agy".into(),
        model: FAKE_MODELS[0].into(),
        model_prefix: None,
    };
    let threads = Threads::open_accounts_with_team(
        database,
        directory.path(),
        spec(),
        connector,
        accounts,
        Budget::default(),
        TeamPolicy {
            lookup: vec![vec![antigravity], team_choice(FAKE_MODELS[1])],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let child = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                kind: Some(TaskKind::Lookup),
                ..task("Look up the answer")
            },
        )
        .await
        .unwrap();
    assert_eq!(child.row.provider, "claude");
    let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
    wait_for_turns(&assistant, 1).await;
}

#[tokio::test]
async fn a_node_with_no_sub_agent_provider_refuses_with_no_choice() {
    use fronde_agent::provider::Provider;

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let mut specification = spec();
    specification.provider = &Provider::AGY;
    let mut accounts = Accounts::default();
    accounts.add_provider(&Provider::AGY, vec![Provider::AGY.id.to_owned()]);
    accounts.insert(binding("google", Provider::AGY.id));
    let (connector, _) = fake_connector(FakeScript::default());
    let threads = Threads::open_accounts(
        database,
        directory.path(),
        specification,
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    let error = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                provider: Some("claude".into()),
                ..task("Delegate")
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "provider \"claude\" cannot run sub-agents here. Do the task yourself."
    );
}

#[tokio::test]
async fn a_stored_antigravity_schedule_starts_no_run() {
    use fronde_agent::provider::Provider;
    use fronde_entity::schedules;
    use sea_orm::ActiveModelTrait;
    use sea_orm::ActiveValue::Set;

    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let mut specification = spec();
    specification.provider = &Provider::AGY;
    specification.account = Some("google".into());
    let mut accounts = Accounts::default();
    accounts.add_provider(&Provider::AGY, vec![Provider::AGY.id.to_owned()]);
    accounts.insert(binding("google", Provider::AGY.id));
    let (connector, handles) = fake_connector(FakeScript::default());
    let threads = Threads::open_accounts(
        database.clone(),
        directory.path(),
        specification,
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    let now = chrono::Utc::now();
    let schedule = schedules::ActiveModel {
        title: Set("Bilan".into()),
        task: Set("Fais le bilan".into()),
        rule: Set("0 9 * * 1".into()),
        provider: Set("agy".into()),
        account: Set(None),
        created_at: Set(now),
        last_run: Set(None),
        next_run: Set(now),
        enabled: Set(true),
        ..Default::default()
    }
    .insert(&database)
    .await
    .unwrap();

    let rows = || async {
        fronde_entity::threads::Entity::find()
            .all(&database)
            .await
            .unwrap()
            .len()
    };
    let before = rows().await;

    let next = now + chrono::TimeDelta::days(7);
    threads.run_schedule(&schedule, now, next).await.unwrap();

    let stored = schedules::Entity::find_by_id(schedule.id)
        .one(&database)
        .await
        .unwrap()
        .unwrap();
    assert!(stored.next_run > now);
    assert_eq!(stored.last_run, None);
    let log = events(&threads.main());
    assert!(
        matches!(
            log.as_slice(),
            [Event::Notice { text }] if text.contains("Antigravity")
        ),
        "{log:?}"
    );
    assert_eq!(rows().await, before, "no thread for the run");
    assert!(handles.lock().unwrap().is_empty());
}

#[tokio::test]
async fn antigravity_holds_results_for_the_owner_and_cannot_run_as_a_sub_agent() {
    use fronde_agent::provider::Provider;

    let directory = tempfile::tempdir().unwrap();
    let data = directory.path();
    let database = fronde_db::open(data).await.unwrap();
    let mut specification = spec();
    specification.provider = &Provider::AGY;
    specification.account = Some("google".into());
    let mut accounts = Accounts::default();
    for (provider, account) in [(&Provider::AGY, "google"), (&Provider::CLAUDE, "claude")] {
        accounts.add_provider(provider, vec![provider.id.to_owned()]);
        accounts.insert(Binding {
            account: account.into(),
            provider: provider.id.into(),
            token: None,
        });
        accounts.set_default(provider.id, account);
    }
    let (connector, handles) = fake_connector(FakeScript::default());
    let threads = Threads::open_accounts(
        database,
        data,
        specification,
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    let error = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                task: "Delegate".into(),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.downcast_ref::<Delegation>(),
        Some(&Delegation::OwnerOnly {
            provider: "Antigravity"
        })
    );

    let main = threads.main();
    let child = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                task: "Delegate".into(),
                provider: Some("claude".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap();
    let assistant = threads.assistant(child.row.id).await.unwrap().unwrap();
    wait_for_turns(&assistant, 1).await;
    wait_until(&main, "the result was not held", |events| {
        events.contains(&held(1))
    })
    .await;
    assert_eq!(handles.lock().unwrap().len(), 1);
    assert_eq!(woken_count(&events(&main)), 0);

    main.send("Show the result".into()).await;
    wait_for_turns(&main, 1).await;
    let record = handles.lock().unwrap()[1].record();
    let text = &record.prompts[0];
    assert!(text.contains("Show the result"));
    assert!(text.contains("sub-agent result(s) came"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_turn_keeps_only_the_difference_it_observed_in_its_own_checkout() {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};

    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let pause = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let (connector, _) = fake_connector(FakeScript {
        updates: vec![text_chunk("I am working.")],
        pause: Some((0, pause.clone())),
        paused: Some(paused.clone()),
        ..FakeScript::default()
    });
    let mut spec = spec();
    spec.held.configured = vec!["a-held-value".into()].into();
    let threads = Threads::open(db.clone(), dir.path(), spec, connector)
        .await
        .unwrap();
    let task = threads
        .create(StartedBy::User, None, "Project")
        .await
        .unwrap();
    let assistant = threads.assistant(task.id).await.unwrap().unwrap();
    let work = fronde_agent::threads::thread_dirs(dir.path(), task.id).work;
    let checkout = work.join("checkout");
    fs::create_dir_all(checkout.join("src")).unwrap();
    fs::write(checkout.join(".git"), "gitdir: /outside").unwrap();
    fs::write(checkout.join(".gitignore"), "private/\n").unwrap();
    let metadata = checkout.metadata().unwrap();
    let binding = serde_json::json!({
        "thread": task.id, "checkout_dev": metadata.dev(), "checkout_ino": metadata.ino(),
    });
    fronde_db::kv::set(
        &db,
        "git-tasks",
        &task.id.to_string(),
        serde_json::to_vec(&binding).unwrap(),
        None,
    )
    .await
    .unwrap();
    let scope = format!("turn-changes:{}:{}", task.id, assistant.log().log_id());
    let read = |key| fronde_db::kv::get(&db, &scope, key);
    fs::write(checkout.join("untouched.rs"), "dirty before the turn\n").unwrap();
    fs::write(
        checkout.join("src/lib.rs"),
        "pre-existing edit\nunchanged\n",
    )
    .unwrap();
    fs::write(checkout.join("old.txt"), "removed\n").unwrap();
    fs::write(
        checkout.join("database.yaml"),
        "dsn: postgres://reader:fixture-before@db.example.test/app\n",
    )
    .unwrap();
    let outside = work.join("not-in-the-checkout.rs");
    fs::write(&outside, "outside the checkout").unwrap();

    assistant.send("Edit".into()).await;
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    assert!(read("1").await.unwrap().is_none());
    fs::write(checkout.join("src/lib.rs"), "first turn\nunchanged\n").unwrap();
    fs::write(checkout.join("new.txt"), "new\n").unwrap();
    fs::remove_file(checkout.join("old.txt")).unwrap();
    fs::write(checkout.join(".env"), "hidden value").unwrap();
    fs::write(checkout.join("notes.txt"), "a-held-value").unwrap();
    fs::write(checkout.join("passwd.txt"), "fixture-opaque").unwrap();
    fs::write(checkout.join("database.yaml"), "dsn: local\n").unwrap();
    fs::write(checkout.join("a-held-value.rs"), "do not show this path").unwrap();
    fs::create_dir_all(checkout.join("private")).unwrap();
    fs::write(checkout.join("private/ignored.rs"), "ignored source").unwrap();
    symlink(&outside, checkout.join("alias.rs")).unwrap();
    fs::hard_link(&outside, checkout.join("second.rs")).unwrap();
    pause.notify_one();
    wait_for_turns(&assistant, 1).await;

    let saved = read("1")
        .await
        .unwrap()
        .expect("a completed turn has a frozen diff");
    let text = std::str::from_utf8(&saved).unwrap();
    for hidden in [
        "untouched.rs",
        "dirty before",
        "outside",
        "a-held-value",
        "hidden value",
        "ignored source",
        "passwd.txt",
        "database.yaml",
        "fixture-opaque",
        "fixture-before",
    ] {
        assert!(!text.contains(hidden), "{text}");
    }
    let changes: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(changes["seq"], 1);
    let files = changes["files"].as_array().unwrap();
    assert_eq!(files.len(), 3, "{text}");
    assert_eq!(files[0]["change"], "added");
    assert_eq!(files[1]["change"], "deleted");
    assert_eq!(files[2]["path"], "src/lib.rs");
    assert_eq!(files[2]["change"], "modified");
    assert!(
        files[2]["patch"]
            .as_str()
            .unwrap()
            .contains("-pre-existing edit\n+first turn\n")
    );
    assert_eq!(files[2]["additions"], 1);
    assert_eq!(files[2]["deletions"], 1);

    // Replacing a directory with another, even one containing a .git, must not look like a rewrite.
    assistant.send("Again".into()).await;
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    fs::rename(&checkout, work.join("moved")).unwrap();
    fs::create_dir(&checkout).unwrap();
    fs::write(checkout.join("other.rs"), "wrong checkout").unwrap();
    pause.notify_one();
    wait_for_turns(&assistant, 2).await;
    assert_eq!(read("1").await.unwrap().unwrap(), saved);
    let rows = fronde_db::kv::values(&db, &scope).await.unwrap();
    assert!(
        rows.iter()
            .all(|row| !String::from_utf8_lossy(row).contains("wrong checkout"))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn stopping_a_project_during_capture_does_not_deliver_or_spend_its_wake() {
    use std::fs;
    use std::os::unix::fs::MetadataExt;

    // Hold the only blocking worker once both fake agents are running, so the checkout
    // snapshot cannot finish before Stop. Neither fake ACP peer uses that worker.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let (threads, pooled) = open_woken(dir.path()).await;
        let parent = new_thread(&threads, StartedBy::User).await;
        assert_eq!(parent.thread(), ThreadId(2));
        parent.send("Start".into()).await;
        until_done(&parent).await;
        assert_eq!(prompts(&pooled, parent.thread()), ["Start"]);
        pooled.gate(ThreadId(3));
        let (child, _) = child_of(&threads, parent.thread(), "Finish").await;
        pooled.until_held(child.thread()).await;
        let checkout = fronde_agent::threads::thread_dirs(dir.path(), parent.thread())
            .work
            .join("checkout");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(checkout.join("lib.rs"), "// starting point\n").unwrap();
        let db = fronde_db::open(dir.path()).await.unwrap();
        let meta = checkout.metadata().unwrap();
        let binding = serde_json::json!({
            "thread": parent.thread(), "checkout_dev": meta.dev(), "checkout_ino": meta.ino(),
        });
        fronde_db::kv::set(
            &db,
            "git-tasks",
            &parent.thread().to_string(),
            serde_json::to_vec(&binding).unwrap(),
            None,
        )
        .await
        .unwrap();

        let (started, occupied) = tokio::sync::oneshot::channel();
        let (release, blocker) = std::sync::mpsc::channel::<()>();
        let occupied_worker = tokio::task::spawn_blocking(move || {
            started.send(()).unwrap();
            let _ = blocker.recv();
        });
        occupied.await.unwrap();
        pooled.open(child.thread());
        wait_until(&parent, "the child never told the parent", |events| {
            children_ended(events) == 1
        })
        .await;
        // The worker is unavailable. A Woken event can only come from committing delivery too
        // early. Let either that event or the wait for capture become observable before Stop.
        let premature = timeout(
            Duration::from_millis(450),
            wait_until(&parent, "the wake did not go out", |events| {
                woken_count(events) > 0
            }),
        )
        .await;
        parent.cancel().await;
        let stopped = timeout(Duration::from_secs(2), until_done(&parent)).await;
        release.send(()).unwrap();
        occupied_worker.await.unwrap();
        assert!(
            premature.is_err(),
            "the wake was committed before the snapshot"
        );
        assert!(
            stopped.is_ok(),
            "Stop waited for the unavailable snapshot worker"
        );
        let shown = events(&parent);
        assert_eq!(woken_count(&shown), 0);
        assert!(matches!(
            shown.last(),
            Some(Event::TurnEnded {
                outcome: TurnOutcome::Cancelled
            })
        ));
        assert_eq!(prompts(&pooled, parent.thread()), ["Start"]);
        assert!(
            threads
                .change_history(parent.thread(), parent.log().log_id())
                .await
                .unwrap()
                .unwrap()
                .turns
                .is_empty()
        );

        parent.send("Next".into()).await;
        until_done(&parent).await;
        let given = prompts(&pooled, parent.thread());
        assert_eq!(given.len(), 2);
        assert!(given[1].starts_with("1 sub-agent result(s) came"));
        assert!(given[1].ends_with("The message:\nNext"));
    });
}
