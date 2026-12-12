use super::*;
use fronde_agent::threads::{OnRejection, final_answer};
use fronde_protocol::team::{TaskKind, TeamPolicy};

const OWNER: &str = "personal-user";
const REJECT: &str = "REJECT\nMissing the last row.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Chat,
    Internal,
    Schedule,
    Nested,
    Unbound,
}

struct Case {
    _directory: tempfile::TempDir,
    db: sea_orm::DatabaseConnection,
    threads: Arc<Threads>,
    parent: Arc<Assistant>,
    turn: u64,
    parent_gate: Arc<Notify>,
    author_gate: Arc<Notify>,
    starts: Arc<Mutex<Vec<&'static str>>>,
}

impl Case {
    async fn new(source: Source, verdict: &'static str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let db = fronde_db::open(directory.path()).await.unwrap();
        let parent_gate = Arc::new(Notify::new());
        let paused = Arc::new(tokio::sync::Semaphore::new(0));
        let author_gate = Arc::new(Notify::new());
        let starts = Arc::new(Mutex::new(Vec::new()));
        let parent_id = match source {
            Source::Schedule | Source::Nested => ThreadId(2),
            _ => ThreadId::MAIN,
        };
        let connector: Connector = Arc::new({
            let (parent, author, calls) =
                (parent_gate.clone(), author_gate.clone(), starts.clone());
            let paused = paused.clone();
            move |spec, resume, events| {
                let spec = spec.clone();
                let paused = paused.clone();
                let (parent, author, calls) = (parent.clone(), author.clone(), calls.clone());
                Box::pin(async move {
                    let mut script = FakeScript {
                        models: true,
                        ..Default::default()
                    };
                    let answer = if spec.thread == parent_id {
                        script.pause = Some((0, parent));
                        script.paused = Some(paused);
                        "Parent"
                    } else if spec.read_only_workspace {
                        let mut calls = calls.lock().unwrap();
                        let first = !calls.contains(&"review");
                        calls.push("review");
                        if first { verdict } else { "PASS" }
                    } else {
                        let mut calls = calls.lock().unwrap();
                        if calls.is_empty() {
                            script.pause = Some((0, author));
                        }
                        calls.push("author");
                        std::fs::write(spec.cwd.join("result.txt"), calls.len().to_string())?;
                        "Wrote the result."
                    };
                    script.updates = vec![text_chunk(answer)];
                    let (transport, _) = fake_agent(script);
                    AgentClient::connect(transport, &spec, resume, events).await
                })
            }
        });
        let mut accounts = Accounts::default();
        accounts.insert(binding("claude", "claude"));
        let threads = Threads::open_accounts_with_team(
            db.clone(),
            directory.path(),
            spec(),
            connector,
            accounts,
            Budget {
                limits: Limits {
                    max_depth: 2,
                    ..Default::default()
                },
                ..Default::default()
            },
            TeamPolicy {
                implement: vec![team_choice(FAKE_MODELS[0])],
                mechanical: vec![team_choice(FAKE_MODELS[0])],
                review: vec![team_choice(FAKE_MODELS[1]), team_choice(FAKE_MODELS[2])],
                ..Default::default()
            },
        )
        .await
        .unwrap();
        if source != Source::Unbound {
            threads.bind_review_owner(OWNER.into()).unwrap();
        }
        match source {
            Source::Schedule => {
                threads
                    .create(StartedBy::Schedule(1), None, "Schedule")
                    .await
                    .unwrap();
            }
            Source::Nested => {
                threads
                    .create(StartedBy::User, Some(ThreadId::MAIN), "Nested")
                    .await
                    .unwrap();
            }
            _ => {}
        }
        let parent = threads.assistant(parent_id).await.unwrap().unwrap();
        if source == Source::Internal {
            parent.try_send("Delegate".into(), None).await.unwrap();
        } else {
            parent.send("Delegate".into()).await;
        }
        timeout(WAIT, paused.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        let turn = parent.current_turn().await.unwrap();
        Self {
            _directory: directory,
            db,
            threads,
            parent,
            turn,
            parent_gate,
            author_gate,
            starts,
        }
    }

    /// Flip the saved preference while the first author is held, before any verdict.
    async fn run(&self, kind: TaskKind, next: OnRejection) -> (TurnOutcome, String) {
        let parent = self.parent.thread();
        let request = ChildTask {
            client_request_id: Some("first".into()),
            kind: Some(kind),
            ..task("Write the result")
        };
        let child = self
            .threads
            .start_child(parent, Some(self.turn), request.clone())
            .await
            .unwrap();
        assert_eq!(child.row.provider, "claude");
        assert_eq!(child.row.account.as_deref(), Some("claude"));
        assert_eq!(child.row.model.as_deref(), Some(FAKE_MODELS[0]));
        next.save(&self.db, OWNER).await.unwrap();
        let retry = self
            .threads
            .start_child(parent, Some(self.turn), request)
            .await
            .unwrap();
        assert!(retry.joined);
        assert_eq!(retry.row.id, child.row.id);
        self.author_gate.notify_one();
        let assistant = self.threads.assistant(child.row.id).await.unwrap().unwrap();
        let events = wait_for_turns(&assistant, 1).await;
        let outcome = events
            .iter()
            .find_map(|event| match event {
                Event::TurnEnded { outcome } => Some(*outcome),
                _ => None,
            })
            .unwrap();
        let (_, _, entries) = self
            .threads
            .read_child(parent, child.row.id, 0)
            .await
            .unwrap();
        self.parent_gate.notify_one();
        wait_for_turns(&self.parent, 1).await;
        (outcome, final_answer(&entries))
    }
}

#[tokio::test]
async fn stops_on_rejection_with_the_findings_and_no_other_author() {
    for kind in [TaskKind::Implement, TaskKind::Mechanical] {
        let case = Case::new(Source::Chat, REJECT).await;
        OnRejection::Stop.save(&case.db, OWNER).await.unwrap();
        let (outcome, answer) = case.run(kind, OnRejection::Node).await;
        assert_eq!(*case.starts.lock().unwrap(), ["author", "review"]);
        assert_eq!(outcome, TurnOutcome::Error);
        assert!(answer.starts_with("Review rejected the changes."));
        assert!(answer.contains("Missing the last row."));
    }
}

#[tokio::test]
async fn missing_or_reset_inherits_the_node_even_if_changed_in_flight() {
    for reset in [false, true] {
        let case = Case::new(Source::Chat, REJECT).await;
        OnRejection::Stop.save(&case.db, "owner").await.unwrap();
        if reset {
            OnRejection::Stop.save(&case.db, OWNER).await.unwrap();
            OnRejection::Node.save(&case.db, OWNER).await.unwrap();
        }
        let result = case.run(TaskKind::Implement, OnRejection::Stop).await;
        assert_eq!(
            *case.starts.lock().unwrap(),
            ["author", "review", "author", "review"]
        );
        assert_eq!(result.0, TurnOutcome::Done);
    }
}

#[tokio::test]
async fn only_a_direct_chat_on_the_owners_root_can_apply_the_override() {
    for source in [
        Source::Internal,
        Source::Schedule,
        Source::Nested,
        Source::Unbound,
    ] {
        let case = Case::new(source, REJECT).await;
        OnRejection::Stop.save(&case.db, OWNER).await.unwrap();
        let result = case.run(TaskKind::Implement, OnRejection::Stop).await;
        assert_eq!(result.0, TurnOutcome::Done);
        assert_eq!(
            *case.starts.lock().unwrap(),
            ["author", "review", "author", "review"]
        );
    }
}

#[tokio::test]
async fn invalid_verdict_still_retries_the_reviewer_not_the_author() {
    let case = Case::new(Source::Chat, "Maybe REJECT").await;
    OnRejection::Stop.save(&case.db, OWNER).await.unwrap();
    let (outcome, answer) = case.run(TaskKind::Implement, OnRejection::Stop).await;
    assert_eq!(*case.starts.lock().unwrap(), ["author", "review", "review"]);
    assert_eq!(outcome, TurnOutcome::Done);
    assert!(answer.starts_with("Review passed."));
}

#[tokio::test]
async fn a_cancelled_chat_is_not_an_internal_turn_while_its_agent_stops() {
    let case = Case::new(Source::Chat, REJECT).await;
    OnRejection::Stop.save(&case.db, OWNER).await.unwrap();
    let turn = Some(case.turn);
    let ended = case.parent.owner_turn(turn).await.unwrap();
    case.parent.cancel().await;
    // The prompt is still held by the fake agent: same seq, not yet marked ending.
    assert!(ended.is_cancelled());
    assert_eq!(case.parent.current_turn().await, turn);
    let parent = case.parent.thread();
    let start = case
        .threads
        .start_child(
            parent,
            turn,
            ChildTask {
                kind: Some(TaskKind::Implement),
                ..task("Do not start")
            },
        )
        .await;
    case.parent_gate.notify_one();
    assert_eq!(delegation(start.unwrap_err()), Delegation::TurnOver);
    assert!(case.threads.children(parent).await.unwrap().0.is_empty());
    assert!(case.starts.lock().unwrap().is_empty());
    wait_for_turns(&case.parent, 1).await;
}

#[tokio::test]
async fn unreadable_setting_blocks_only_a_new_eligible_start() {
    let case = Case::new(Source::Chat, REJECT).await;
    fronde_db::kv::set(
        &case.db,
        "delegated-review-v1",
        OWNER,
        b"broken".to_vec(),
        None,
    )
    .await
    .unwrap();
    let request = ChildTask {
        kind: Some(TaskKind::Implement),
        ..task("Write")
    };
    let start = |seq| {
        case.threads
            .start_child(case.parent.thread(), Some(seq), request.clone())
    };
    assert_eq!(
        delegation(start(case.turn + 1).await.unwrap_err()),
        Delegation::TurnOver
    );
    let error = delegation(start(case.turn).await.unwrap_err()).to_string();
    assert!(error.contains("review preference"));
    assert!(!error.contains(OWNER));
    assert!(case.starts.lock().unwrap().is_empty());
    let plain = case
        .threads
        .start_child(
            case.parent.thread(),
            Some(case.turn),
            ChildTask {
                provider: Some("claude".into()),
                account: Some("claude".into()),
                model: Some(FAKE_MODELS[1].into()),
                ..task("Explicit route")
            },
        )
        .await
        .unwrap();
    assert_eq!(plain.row.model.as_deref(), Some(FAKE_MODELS[1]));
    case.author_gate.notify_one();
    let assistant = case.threads.assistant(plain.row.id).await.unwrap().unwrap();
    wait_for_turns(&assistant, 1).await;
    assert_eq!(*case.starts.lock().unwrap(), ["author"]);
    case.parent_gate.notify_one();
    wait_for_turns(&case.parent, 1).await;
}
