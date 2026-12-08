//! Threads on Codex: a sub-agent on another provider than its parent's, and an account that
//! signs in by device code on a card before its agent starts. The login program is a shell
//! script; no real sign-in, model or Codex home is touched.

#![cfg(unix)]

use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::{Assistant, Connector};
use fronde_agent::fake::{FakeScript, fake_agent, text_chunk};
use fronde_agent::log::{Event, TurnOutcome};
use fronde_agent::provider::Provider;
use fronde_agent::sign_in::{DeviceLogin, SignIn};
use fronde_agent::threads::{Accounts, Binding, Budget, ChildTask, Delegation, ThreadId, Threads};
use fronde_protocol::{Card, Outcome, Response};
use fronde_requests::Requests;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(10);

fn spec(provider: &'static Provider) -> AgentSpec {
    AgentSpec {
        thread: ThreadId::MAIN,
        provider,
        command: vec!["claude-agent-acp".into()],
        env: Vec::new(),
        cwd: "/srv/fronde/agent".into(),
        home: "/srv/fronde/home".into(),
        write: Vec::new(),
        hub_url: "http://127.0.0.1:7878/mcp".into(),
        hub_token: "hub-token".into(),
        oauth_token: None,
        system_prompt: "You are Fronde.".into(),
        usage: None,
        account: None,
    }
}

/// A connector starting fake agents that answer "Bonjour", keeping each spec it was given. The
/// first `refuse` starts fail as a signed-out agent's.
fn connector(refuse: usize) -> (Connector, Arc<Mutex<Vec<AgentSpec>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let connector: Connector = Arc::new({
        let seen = seen.clone();
        move |spec: &AgentSpec, resume, events| {
            let (spec, seen) = (spec.clone(), seen.clone());
            Box::pin(async move {
                let starts = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(spec.clone());
                    seen.len()
                };
                if starts <= refuse {
                    return Err(agent_client_protocol::Error::auth_required().into());
                }
                let script = FakeScript {
                    updates: vec![text_chunk("Bonjour")],
                    ..FakeScript::default()
                };
                let (transport, _handle) = fake_agent(script);
                AgentClient::connect(transport, &spec, resume, events).await
            })
        }
    });
    (connector, seen)
}

fn binding(account: &str, provider: &str) -> Binding {
    Binding {
        account: account.into(),
        provider: provider.into(),
        token: None,
    }
}

/// A login program that prints a page and a code, then waits for `go` (exits 0, after making
/// `signed`) or `fail` (exits 1) in its directory.
struct Scripted {
    dir: PathBuf,
    calls: Mutex<Vec<(String, bool)>>,
}

impl Scripted {
    fn new(dir: &Path) -> Arc<Self> {
        let program = dir.join("codex");
        std::fs::write(
            &program,
            "#!/bin/sh\n\
             echo 'Open this link: https://auth.example.com/codex/device'\n\
             echo 'Enter this one-time code' >&2\n\
             echo '   WXYZ-1234'\n\
             while [ ! -e \"$DIR/go\" ] && [ ! -e \"$DIR/fail\" ]; do sleep 0.05; done\n\
             [ -e \"$DIR/fail\" ] && exit 1\n\
             : > \"$DIR/signed\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        Arc::new(Self {
            dir: dir.to_path_buf(),
            calls: Mutex::default(),
        })
    }

    fn release(&self, outcome: &str) {
        std::fs::write(self.dir.join(outcome), "").unwrap();
    }
}

impl SignIn for Scripted {
    fn login(
        &self,
        provider: &'static Provider,
        account: &str,
        again: bool,
    ) -> anyhow::Result<Option<DeviceLogin>> {
        self.calls.lock().unwrap().push((account.to_owned(), again));
        if provider.id != "codex" || !again && self.dir.join("signed").exists() {
            return Ok(None);
        }
        Ok(Some(DeviceLogin {
            program: self.dir.join("codex"),
            args: vec!["login".into(), "--device-auth".into()],
            env: vec![
                ("PATH".into(), "/usr/bin:/bin".into()),
                ("DIR".into(), self.dir.to_str().unwrap().into()),
            ],
            cwd: self.dir.clone(),
        }))
    }
}

/// Threads whose main thread runs on Codex, account `work`, signed in by `sign_in`, with the
/// requests that show its cards.
async fn codex_threads(
    dir: &Path,
    connector: Connector,
    sign_in: Arc<Scripted>,
) -> (Arc<Threads>, Arc<Requests>) {
    let mut accounts = Accounts::default();
    accounts.insert(binding("work", "codex"));
    accounts.add_provider(&Provider::CODEX, vec!["codex-acp".into()]);
    accounts.set_sign_in(sign_in);
    let db = fronde_db::open(dir).await.unwrap();
    let threads = Threads::open_accounts(
        db,
        dir,
        spec(&Provider::CODEX),
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    let db = fronde_db::open(dir).await.unwrap();
    let requests = Requests::open(db, threads.clone()).await.unwrap();
    threads.set_requests(&requests).await;
    (threads, requests)
}

fn events(assistant: &Assistant) -> Vec<Event> {
    assistant
        .log()
        .since(0)
        .into_iter()
        .map(|entry| entry.event)
        .collect()
}

async fn until(assistant: &Assistant, done: impl Fn(&[Event]) -> bool) -> Vec<Event> {
    timeout(WAIT, async {
        loop {
            let events = events(assistant);
            if done(&events) {
                return events;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never came: {:?}", events(assistant)))
}

/// The sign-in card, once shown: its id and card.
async fn sign_in_card(assistant: &Assistant) -> (u64, Card) {
    let events = until(assistant, |events| {
        events
            .iter()
            .any(|event| matches!(event, Event::Request { .. }))
    })
    .await;
    events
        .into_iter()
        .find_map(|event| match event {
            Event::Request { id, card, .. } => Some((id, card)),
            _ => None,
        })
        .unwrap()
}

fn turn_ended(events: &[Event]) -> Option<TurnOutcome> {
    events.iter().find_map(|event| match event {
        Event::TurnEnded { outcome } => Some(*outcome),
        _ => None,
    })
}

fn notices(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A sub-agent may run on Codex while its parent runs on Claude: its row and its agent's spec
/// are Codex's, on Codex's account.
#[tokio::test]
async fn a_sub_agent_runs_on_codex() {
    let dir = tempfile::tempdir().unwrap();
    let (connector, seen) = connector(0);
    let mut accounts = Accounts::default();
    accounts.insert(binding("alix", "claude"));
    accounts.insert(binding("work", "codex"));
    accounts.add_provider(&Provider::CLAUDE, vec!["claude-agent-acp".into()]);
    accounts.add_provider(&Provider::CODEX, vec!["codex-acp".into()]);
    let db = fronde_db::open(dir.path()).await.unwrap();
    let threads = Threads::open_accounts(
        db,
        dir.path(),
        spec(&Provider::CLAUDE),
        connector,
        accounts,
        Budget::default(),
    )
    .await
    .unwrap();
    assert_eq!(threads.providers(), ["claude", "codex"]);
    let gemini = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                task: "Mesure la porte".into(),
                provider: Some("gemini".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap_err();
    assert!(
        matches!(
            gemini.downcast_ref::<Delegation>(),
            Some(Delegation::Provider { given, configured })
                if given == "gemini" && configured == "claude, codex"
        ),
        "{gemini:#}"
    );
    let started = threads
        .start_child(
            ThreadId::MAIN,
            None,
            ChildTask {
                task: "Mesure la porte".into(),
                provider: Some("codex".into()),
                ..ChildTask::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(started.row.provider, "codex");
    assert_eq!(started.row.account, None);
    let child = threads.assistant(started.row.id).await.unwrap().unwrap();
    let events = until(&child, |events| turn_ended(events).is_some()).await;
    assert_eq!(turn_ended(&events), Some(TurnOutcome::Done), "{events:?}");
    let seen = seen.lock().unwrap();
    let spec = seen.last().unwrap();
    assert_eq!(spec.provider.id, "codex");
    assert_eq!(spec.command, ["codex-acp"]);
    assert_eq!(spec.account.as_deref(), Some("work"));
}

/// A main thread made on Claude moves to Codex once only Codex accounts are configured, and
/// its agent starts there.
#[tokio::test]
async fn the_main_thread_follows_the_configured_provider() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut accounts = Accounts::default();
        accounts.insert(binding("alix", "claude"));
        accounts.add_provider(&Provider::CLAUDE, vec!["claude-agent-acp".into()]);
        let db = fronde_db::open(dir.path()).await.unwrap();
        let (connector, _) = connector(0);
        Threads::open_accounts(
            db,
            dir.path(),
            spec(&Provider::CLAUDE),
            connector,
            accounts,
            Budget::default(),
        )
        .await
        .unwrap();
    }
    let scripted = Scripted::new(dir.path());
    scripted.release("signed");
    let (connector, seen) = connector(0);
    let (threads, _requests) = codex_threads(dir.path(), connector, scripted).await;
    let main = threads.main();
    main.send("Salut".into()).await;
    let events = until(&main, |events| turn_ended(events).is_some()).await;
    assert_eq!(turn_ended(&events), Some(TurnOutcome::Done), "{events:?}");
    let seen = seen.lock().unwrap();
    let spec = seen.last().unwrap();
    assert_eq!(spec.provider.id, "codex");
    assert_eq!(spec.account.as_deref(), Some("work"));
}

/// An account not signed in shows the login's page and code on a card of the turn; the login's
/// end closes the card, says so, and the agent starts.
#[tokio::test]
async fn a_codex_account_signs_in_on_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new(dir.path());
    let (connector, seen) = connector(0);
    let (threads, _requests) = codex_threads(dir.path(), connector, scripted.clone()).await;
    let main = threads.main();
    main.send("Salut".into()).await;
    let (id, card) = sign_in_card(&main).await;
    let Card::Form {
        message,
        fields,
        url,
        ..
    } = card
    else {
        panic!("not a form: {card:?}")
    };
    assert!(fields.is_empty());
    assert_eq!(
        url.as_deref(),
        Some("https://auth.example.com/codex/device")
    );
    assert!(
        message.starts_with("Connecter le compte Codex « work »"),
        "{message}"
    );
    assert!(message.contains("WXYZ-1234"), "{message}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "the agent started before the sign-in"
    );

    scripted.release("go");
    let ended = until(&main, |events| turn_ended(events).is_some()).await;
    assert_eq!(turn_ended(&ended), Some(TurnOutcome::Done), "{ended:?}");
    assert!(ended.iter().any(|event| matches!(
        event,
        Event::RequestClosed { id: closed, outcome: Outcome::Cancelled, .. } if *closed == id
    )));
    assert_eq!(notices(&ended), ["Compte Codex « work » connecté."]);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(
        *scripted.calls.lock().unwrap(),
        [("work".to_owned(), false)]
    );

    // Signed in: the next start needs no login.
    assert!(main.stop_agent().await);
    main.send("Encore".into()).await;
    until(&main, |events| {
        events
            .iter()
            .filter(|event| matches!(event, Event::TurnEnded { .. }))
            .count()
            == 2
    })
    .await;
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(
        events(&main)
            .iter()
            .filter(|event| matches!(event, Event::Request { .. }))
            .count(),
        1
    );
}

/// A login that fails, or a card the person refuses, fails the turn with how to try again.
#[tokio::test]
async fn a_failed_or_refused_sign_in_says_how_to_retry() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new(dir.path());
    let (connector, seen) = connector(0);
    let (threads, requests) = codex_threads(dir.path(), connector, scripted.clone()).await;
    let main = threads.main();

    main.send("Salut".into()).await;
    sign_in_card(&main).await;
    scripted.release("fail");
    let events = until(&main, |events| turn_ended(events).is_some()).await;
    assert_eq!(turn_ended(&events), Some(TurnOutcome::Error));
    let shown = notices(&events);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(
        shown[0].contains("n'a pas abouti") && shown[0].contains("fronde account login work"),
        "{shown:?}"
    );
    std::fs::remove_file(dir.path().join("fail")).unwrap();

    main.send("Encore".into()).await;
    let card = until(&main, |events| {
        events
            .iter()
            .filter(|event| matches!(event, Event::Request { .. }))
            .count()
            == 2
    })
    .await
    .into_iter()
    .filter_map(|event| match event {
        Event::Request { id, .. } => Some(id),
        _ => None,
    })
    .next_back()
    .unwrap();
    requests
        .answer(card, Response::Decline, "alix")
        .await
        .unwrap();
    let events = until(&main, |events| {
        events
            .iter()
            .filter(|event| matches!(event, Event::TurnEnded { .. }))
            .count()
            == 2
    })
    .await;
    assert!(
        notices(&events)
            .last()
            .is_some_and(|notice| notice.contains("refusée")),
        "{events:?}"
    );
    assert!(seen.lock().unwrap().is_empty());
    assert!(!dir.path().join("signed").exists());
}

/// An agent that says at its start that it is signed out gets one login, then one start more.
#[tokio::test]
async fn a_signed_out_agent_signs_in_again() {
    let dir = tempfile::tempdir().unwrap();
    let scripted = Scripted::new(dir.path());
    std::fs::write(dir.path().join("signed"), "").unwrap();
    let (connector, seen) = connector(1);
    let (threads, _requests) = codex_threads(dir.path(), connector, scripted.clone()).await;
    let main = threads.main();
    main.send("Salut".into()).await;
    sign_in_card(&main).await;
    scripted.release("go");
    let events = until(&main, |events| turn_ended(events).is_some()).await;
    assert_eq!(turn_ended(&events), Some(TurnOutcome::Done), "{events:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);
    assert_eq!(
        *scripted.calls.lock().unwrap(),
        [("work".to_owned(), false), ("work".to_owned(), true)]
    );
}
