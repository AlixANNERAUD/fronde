use async_trait::async_trait;
use fronde_entity::requests;
use fronde_protocol::{
    Card, ChoiceAnswer, ChoiceOption, Field, FieldValue, Outcome, PermissionChoice, PermissionKind,
    RequestId, Response,
};
use fronde_requests::{
    Ask, Caller, HeldSecret, Journal, LateAnswer, Redactor, Refusal, Requests, Resolution, Reused,
    ThreadId,
};
use sea_orm::{ActiveValue::Set, ConnectionTrait, EntityTrait};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const TOPIC: &str = "conversation";
const WAIT: Duration = Duration::from_secs(10);

/// What the journal was asked to show.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shown {
    Announced {
        id: RequestId,
        from: Option<String>,
    },
    Closed {
        id: RequestId,
        outcome: Outcome,
        by: Option<String>,
    },
}

#[derive(Default)]
struct FakeJournal {
    shown: Mutex<Vec<Shown>>,
    /// Who asked each request announced, in order.
    callers: Mutex<Vec<Caller>>,
    refuse: Mutex<bool>,
    /// When set, showing an end waits for this notify, `holding` set meanwhile.
    hold_close: Mutex<Option<Arc<Notify>>>,
    holding: AtomicBool,
    /// The late answers given, with the thread and stream they went to.
    late: Mutex<Vec<(ThreadId, String, LateAnswer)>>,
}

impl FakeJournal {
    fn shown(&self) -> Vec<Shown> {
        self.shown.lock().unwrap().clone()
    }

    fn late(&self) -> Vec<(ThreadId, String, LateAnswer)> {
        self.late.lock().unwrap().clone()
    }
}

/// The value that the fake journal holds.
const HELD: &str = "canary-held";

#[async_trait]
impl Journal for FakeJournal {
    async fn redactor(&self, _caller: &Caller) -> Redactor {
        Box::new(|text: &str| text.replace(HELD, "<secret>"))
    }

    async fn announce(
        &self,
        topic: &str,
        id: RequestId,
        _card: &Card,
        caller: &Caller,
    ) -> anyhow::Result<u64> {
        assert_eq!(topic, TOPIC);
        let from = caller.from();
        if *self.refuse.lock().unwrap() {
            anyhow::bail!("disk full");
        }
        self.callers.lock().unwrap().push(caller.clone());
        let mut shown = self.shown.lock().unwrap();
        shown.push(Shown::Announced {
            id,
            from: from.map(str::to_owned),
        });
        Ok(shown.len() as u64)
    }

    async fn close(
        &self,
        _topic: &str,
        id: RequestId,
        outcome: &Outcome,
        by: Option<&str>,
    ) -> anyhow::Result<()> {
        let hold = self.hold_close.lock().unwrap().clone();
        if let Some(gate) = hold {
            self.holding.store(true, Ordering::SeqCst);
            gate.notified().await;
        }
        self.shown.lock().unwrap().push(Shown::Closed {
            id,
            outcome: outcome.clone(),
            by: by.map(str::to_owned),
        });
        Ok(())
    }

    async fn answered_late(
        &self,
        thread: ThreadId,
        topic: &str,
        answer: LateAnswer,
    ) -> anyhow::Result<()> {
        self.late
            .lock()
            .unwrap()
            .push((thread, topic.to_owned(), answer));
        Ok(())
    }
}

const ALIX: &str = "alix";

fn option(label: &str) -> ChoiceOption {
    ChoiceOption {
        label: label.into(),
        description: None,
        preview: None,
        recommended: false,
    }
}

fn question() -> Card {
    Card::Form {
        message: String::new(),
        fields: vec![Field::Choice {
            key: "q1".into(),
            header: Some("Appli".into()),
            question: "Laquelle ?".into(),
            options: vec![option("Mealie"), option("Seerr")],
            multi: false,
            other: true,
            required: true,
            note: true,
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

fn ask() -> Ask {
    Ask {
        topic: TOPIC.into(),
        turn: Some(1),
        caller: Caller::Thread(ThreadId::MAIN),
        client_request_id: None,
        card: question(),
        admin_only: false,
        timeout: Duration::from_secs(600),
        tied: false,
        secret_fields: false,
        proposal: None,
    }
}

fn pick(label: &str) -> Response {
    Response::Form {
        values: [(
            "q1".to_owned(),
            ChoiceAnswer {
                selected: vec![label.into()],
                ..ChoiceAnswer::default()
            }
            .into(),
        )]
        .into(),
    }
}

async fn open(dir: &std::path::Path) -> (Arc<Requests>, Arc<FakeJournal>) {
    let db = fronde_db::open(dir).await.unwrap();
    let journal = Arc::new(FakeJournal::default());
    let requests = Requests::open(db, journal.clone()).await.unwrap();
    (requests, journal)
}

async fn row(dir: &std::path::Path, id: RequestId) -> requests::Model {
    let db = fronde_db::open(dir).await.unwrap();
    requests::Entity::find_by_id(id as i64)
        .one(&db)
        .await
        .unwrap()
        .unwrap()
}

async fn resolved(waiter: fronde_requests::Waiter) -> Resolution {
    tokio::time::timeout(WAIT, waiter.wait()).await.unwrap()
}

/// A card is stored without the held value, and its asker still gets its own label. A proposal
/// that holds it is not stored at all.
#[tokio::test]
async fn a_held_value_is_never_stored() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let mut asked = ask();
    asked.client_request_id = Some(format!("retry-{HELD}"));
    asked.card = serde_json::from_value(serde_json::json!({
        "kind": "form",
        "message": format!("Envoyer {HELD} ?"),
        "fields": [{"type": "choice", "key": "q1", "question": "?", "required": true,
            "options": [{"label": format!("Avec {HELD}")}, {"label": "Sans"}]}],
    }))
    .unwrap();
    let waiter = requests.ask(asked.clone()).await.unwrap();
    let again = requests.ask(asked).await.unwrap();
    let id = waiter.id();
    assert_eq!(again.id(), id);
    let answer = |label: &str| Response::Form {
        values: [(
            "q1".to_owned(),
            FieldValue::Choice(ChoiceAnswer {
                selected: vec![label.to_owned()],
                ..ChoiceAnswer::default()
            }),
        )]
        .into(),
    };
    requests
        .answer(id, answer("Avec <secret>"), "alix")
        .await
        .unwrap();
    for waiter in [waiter, again] {
        assert_eq!(
            waiter.wait().await,
            Resolution::Answered(answer(&format!("Avec {HELD}")))
        );
    }
    let stored = row(dir.path(), id).await;
    let stored = format!(
        "{} {:?} {:?}",
        stored.card, stored.response, stored.client_request_id
    );
    assert!(!stored.contains("canary"), "{stored}");

    let mut proposal = ask();
    proposal.card = serde_json::from_value(serde_json::json!({
        "kind": "form", "message": "memory/MEMORY.md", "fields": [],
    }))
    .unwrap();
    proposal.proposal = Some(serde_json::json!({"text": format!("Le code est {HELD}")}));
    let shown = journal.shown().len();
    let refused = requests.ask(proposal).await.expect_err("refused");
    assert!(refused.is::<HeldSecret>(), "{refused:#}");
    assert!(!refused.to_string().contains("canary"), "{refused}");

    // A client's name is stored and shown as it is.
    let mut named = ask();
    named.caller = Caller::Mcp(format!("client {HELD}"));
    let refused = requests.ask(named).await.expect_err("refused");
    assert!(refused.is::<HeldSecret>(), "{refused:#}");
    assert!(!refused.to_string().contains("canary"), "{refused}");
    assert_eq!(journal.shown().len(), shown);
    assert!(requests.pending_by_topic().await.unwrap().is_empty());
}

#[tokio::test]
async fn ask_announces_then_waits() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let mut outside = ask();
    outside.caller = Caller::Mcp("Codex".into());
    let waiter = requests.ask(outside).await.unwrap();
    let id = waiter.id();
    assert_eq!(
        journal.shown(),
        [Shown::Announced {
            id,
            from: Some("Codex".into())
        }]
    );
    let saved = row(dir.path(), id).await;
    assert_eq!(saved.status, "pending");
    assert_eq!(saved.caller, "mcp:Codex");
    assert_eq!(saved.kind, "form");
    assert_eq!(saved.turn, Some(1));
    assert_eq!(saved.stream_seq, Some(1));
    assert!(saved.expires_at.is_some());

    let waiting = tokio::spawn(waiter.wait());
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished());
    requests.answer(id, pick("Seerr"), ALIX).await.unwrap();
    assert_eq!(
        tokio::time::timeout(WAIT, waiting).await.unwrap().unwrap(),
        Resolution::Answered(pick("Seerr"))
    );
    assert_eq!(
        journal.shown()[1],
        Shown::Closed {
            id,
            outcome: Outcome::Answered {
                summary: "Seerr".into()
            },
            by: Some("alix".into())
        }
    );
    let saved = row(dir.path(), id).await;
    assert_eq!(saved.status, "answered");
    assert_eq!(saved.answered_by.as_deref(), Some("alix"));
    assert!(saved.resolved_at.is_some());
    assert_eq!(
        serde_json::from_value::<Response>(saved.response.unwrap()).unwrap(),
        pick("Seerr")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn first_answer_wins() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    for _ in 0..10 {
        let waiter = requests.ask(ask()).await.unwrap();
        let id = waiter.id();
        let answers: Vec<_> = ["Mealie", "Seerr"]
            .into_iter()
            .map(|label| {
                let requests = requests.clone();
                tokio::spawn(async move { requests.answer(id, pick(label), ALIX).await })
            })
            .collect();
        let mut results = Vec::new();
        for answer in answers {
            results.push(answer.await.unwrap());
        }
        let won: Vec<_> = results.iter().filter(|r| r.is_ok()).collect();
        assert_eq!(won.len(), 1, "{results:?}");
        assert!(results.contains(&Err(Refusal::Closed)), "{results:?}");
        let Resolution::Answered(winner) = resolved(waiter).await else {
            panic!("not answered");
        };
        let stored: Response =
            serde_json::from_value(row(dir.path(), id).await.response.unwrap()).unwrap();
        assert_eq!(stored, winner);
        let closes = journal
            .shown()
            .iter()
            .filter(|shown| matches!(shown, Shown::Closed { id: closed, .. } if *closed == id))
            .count();
        assert_eq!(closes, 1);
    }
}

#[tokio::test]
async fn an_unknown_request_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    assert_eq!(
        requests.answer(999, pick("Seerr"), ALIX).await,
        Err(Refusal::Unknown)
    );
}

#[tokio::test]
async fn answer_is_validated() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let id = requests.ask(ask()).await.unwrap().id();
    let refused = requests.answer(id, pick("Nextcloud"), ALIX).await;
    let Err(Refusal::Invalid(invalid)) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(invalid.key.as_deref(), Some("q1"));
    assert_eq!(
        Refusal::Invalid(invalid).to_string(),
        "« Nextcloud » n'est pas une des réponses proposées."
    );
    let two = Response::Form {
        values: [(
            "q1".to_owned(),
            ChoiceAnswer {
                selected: vec!["Mealie".into(), "Seerr".into()],
                ..ChoiceAnswer::default()
            }
            .into(),
        )]
        .into(),
    };
    assert!(matches!(
        requests.answer(id, two, ALIX).await,
        Err(Refusal::Invalid(_))
    ));
    let none = Response::Form {
        values: Default::default(),
    };
    assert!(matches!(
        requests.answer(id, none, ALIX).await,
        Err(Refusal::Invalid(_))
    ));
    let wrong_kind = Response::Permission {
        choice: "allow_once".into(),
    };
    assert!(matches!(
        requests.answer(id, wrong_kind, ALIX).await,
        Err(Refusal::Invalid(_))
    ));
    // Each refusal left the request as it was.
    assert_eq!(row(dir.path(), id).await.status, "pending");
    assert_eq!(journal.shown().len(), 1);
    requests.answer(id, Response::Decline, ALIX).await.unwrap();
    assert_eq!(row(dir.path(), id).await.status, "declined");
}

#[tokio::test]
async fn decline_resolves_as_declined() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let waiter = requests.ask(ask()).await.unwrap();
    let id = waiter.id();
    requests.answer(id, Response::Decline, ALIX).await.unwrap();
    assert_eq!(resolved(waiter).await, Resolution::Declined);
    assert_eq!(
        journal.shown()[1],
        Shown::Closed {
            id,
            outcome: Outcome::Declined,
            by: Some("alix".into())
        }
    );
    assert_eq!(row(dir.path(), id).await.response, None);
}

#[tokio::test]
async fn retry_with_client_request_id_reuses_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let mut first = ask();
    first.client_request_id = Some("retry-1".into());
    let one = requests.ask(first.clone()).await.unwrap();
    let two = requests.ask(first.clone()).await.unwrap();
    assert_eq!(one.id(), two.id());
    assert_eq!(journal.shown().len(), 1, "one card");

    // Another caller with the same id gets its own request.
    let mut other = first.clone();
    other.caller = Caller::Mcp("Codex".into());
    let three = requests.ask(other).await.unwrap();
    assert_ne!(three.id(), one.id());

    requests
        .answer(one.id(), pick("Mealie"), ALIX)
        .await
        .unwrap();
    assert_eq!(resolved(one).await, Resolution::Answered(pick("Mealie")));
    assert_eq!(resolved(two).await, Resolution::Answered(pick("Mealie")));
    // A retry after the answer gets the answer at once.
    let late = requests.ask(first).await.unwrap();
    assert_eq!(resolved(late).await, Resolution::Answered(pick("Mealie")));
}

/// `ask` with another question, under the same `client_request_id`.
fn other_question(mut ask: Ask) -> Ask {
    let Card::Form { fields, .. } = &mut ask.card else {
        unreachable!("a question");
    };
    let Field::Choice { question, .. } = &mut fields[0] else {
        unreachable!()
    };
    *question = "Et laquelle ensuite ?".into();
    ask
}

fn with_id(mut ask: Ask, id: &str) -> Ask {
    ask.client_request_id = Some(id.into());
    ask
}

fn reused(error: anyhow::Error) -> Reused {
    error
        .downcast::<Reused>()
        .unwrap_or_else(|error| panic!("not a reused id: {error:#}"))
}

#[tokio::test]
async fn reused_id_with_another_question_does_not_get_the_old_answer() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let first = requests.ask(with_id(ask(), "q1")).await.unwrap();
    // Still pending: another question under its id is refused, and shows no card.
    let error = requests
        .ask(with_id(other_question(ask()), "q1"))
        .await
        .unwrap_err();
    assert_eq!(
        reused(error),
        Reused {
            client_request_id: "q1".into()
        }
    );
    assert_eq!(journal.shown().len(), 1);

    requests
        .answer(first.id(), pick("Mealie"), ALIX)
        .await
        .unwrap();
    assert_eq!(resolved(first).await, Resolution::Answered(pick("Mealie")));
    // Answered: another question under the same id is a new request, never the old answer.
    let second = requests
        .ask(with_id(other_question(ask()), "q1"))
        .await
        .unwrap();
    assert_ne!(second.id(), 0);
    assert_eq!(row(dir.path(), second.id()).await.status, "pending");
    requests
        .answer(second.id(), pick("Seerr"), ALIX)
        .await
        .unwrap();
    assert_eq!(resolved(second).await, Resolution::Answered(pick("Seerr")));
}

#[tokio::test]
async fn same_id_in_a_new_turn_is_a_new_request() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let first = requests.ask(with_id(ask(), "q1")).await.unwrap();
    let id = first.id();
    requests.answer(id, pick("Mealie"), ALIX).await.unwrap();
    resolved(first).await;

    // The assistant asks the very same question in its next turn: the user answers again.
    let mut next_turn = with_id(ask(), "q1");
    next_turn.turn = Some(9);
    let again = requests.ask(next_turn.clone()).await.unwrap();
    assert_ne!(again.id(), id);
    assert_eq!(journal.shown().len(), 3, "a second card");
    let waiting = tokio::spawn(again.wait());
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished(), "not the old answer");

    // Outside a turn, the assistant's id names nothing to join either.
    let mut no_turn = with_id(ask(), "q2");
    no_turn.turn = None;
    let one = requests.ask(no_turn.clone()).await.unwrap();
    reused(requests.ask(no_turn).await.unwrap_err());
    requests.cancel(one.id()).await.unwrap();
    waiting.abort();
}

#[tokio::test]
async fn outside_clients_of_one_name_join_only_the_same_question() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let codex = |ask: Ask| Ask {
        caller: Caller::Mcp("Codex".into()),
        turn: None,
        ..with_id(ask, "q1")
    };
    // Two clients both called Codex, each with its own question and the same id.
    let one = requests.ask(codex(ask())).await.unwrap();
    reused(
        requests
            .ask(codex(other_question(ask())))
            .await
            .unwrap_err(),
    );
    requests
        .answer(one.id(), pick("Mealie"), ALIX)
        .await
        .unwrap();
    resolved(one).await;
    // The other one asks again once the first is answered: its own card, not that answer.
    let two = requests.ask(codex(other_question(ask()))).await.unwrap();
    assert_eq!(journal.shown().len(), 3);
    requests
        .answer(two.id(), pick("Seerr"), ALIX)
        .await
        .unwrap();
    assert_eq!(resolved(two).await, Resolution::Answered(pick("Seerr")));

    // A genuine retry within the timeout gets the answer at once.
    let retry = requests.ask(codex(other_question(ask()))).await.unwrap();
    assert_eq!(resolved(retry).await, Resolution::Answered(pick("Seerr")));
    // Once the first request's time is over, the same question is asked anew.
    let mut short = codex(ask());
    short.client_request_id = Some("q3".into());
    short.timeout = Duration::from_millis(100);
    let first = requests.ask(short.clone()).await.unwrap();
    requests
        .answer(first.id(), pick("Mealie"), ALIX)
        .await
        .unwrap();
    resolved(first).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let late = requests.ask(short).await.unwrap();
    let waiting = tokio::spawn(late.wait());
    tokio::task::yield_now().await;
    assert!(!waiting.is_finished(), "not the old answer");
    waiting.abort();
}

#[tokio::test]
async fn genuine_retry_in_the_same_turn_joins() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let one = requests.ask(with_id(ask(), "q1")).await.unwrap();
    let two = requests.ask(with_id(ask(), "q1")).await.unwrap();
    assert_eq!(one.id(), two.id());
    assert_eq!(journal.shown().len(), 1, "one card");
    requests
        .answer(one.id(), pick("Seerr"), ALIX)
        .await
        .unwrap();
    assert_eq!(resolved(one).await, Resolution::Answered(pick("Seerr")));
    assert_eq!(resolved(two).await, Resolution::Answered(pick("Seerr")));
    let late = requests.ask(with_id(ask(), "q1")).await.unwrap();
    assert_eq!(resolved(late).await, Resolution::Answered(pick("Seerr")));
}

#[tokio::test]
async fn cancelled_request_is_not_joined() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let one = requests.ask(with_id(ask(), "q1")).await.unwrap();
    requests.cancel(one.id()).await.unwrap();
    assert_eq!(resolved(one).await, Resolution::Cancelled);
    let again = requests.ask(with_id(ask(), "q1")).await.unwrap();
    assert_eq!(row(dir.path(), again.id()).await.status, "pending");
    assert_eq!(journal.shown().len(), 3);
}

#[tokio::test]
async fn waiter_expires_even_when_the_database_cannot_close() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    // Every expiry fails in the database, the timer's and the waiter's own attempt.
    let db = fronde_db::open(dir.path()).await.unwrap();
    db.execute_unprepared(
        "CREATE TRIGGER fail_expiry BEFORE UPDATE OF status ON requests \
         WHEN NEW.status = 'expired' BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .await
    .unwrap();
    let mut short = ask();
    short.timeout = Duration::from_millis(100);
    let waiter = requests.ask(short).await.unwrap();
    let id = waiter.id();
    assert_eq!(resolved(waiter).await, Resolution::Expired);
    // The row could not change; the next start expires it.
    assert_eq!(row(dir.path(), id).await.status, "pending");
    assert_eq!(journal.shown().len(), 1);
}

#[tokio::test]
async fn timeouts_expire_and_wake_the_waiter() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let mut short = ask();
    // Real time: the database pool's own timeouts would fire at once on a paused clock.
    short.timeout = Duration::from_millis(200);
    let waiter = requests.ask(short).await.unwrap();
    let id = waiter.id();
    assert_eq!(resolved(waiter).await, Resolution::Expired);
    assert_eq!(row(dir.path(), id).await.status, "expired");
    assert_eq!(
        journal.shown()[1],
        Shown::Closed {
            id,
            outcome: Outcome::Expired,
            by: None
        }
    );
    assert_eq!(
        requests.answer(id, pick("Seerr"), ALIX).await,
        Err(Refusal::Closed)
    );
}

#[tokio::test]
async fn cancel_turn_cancels_only_that_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let first = requests.ask(ask()).await.unwrap();
    let mut later = ask();
    later.turn = Some(5);
    let second = requests.ask(later).await.unwrap();
    let mut outside = ask();
    outside.turn = None;
    outside.caller = Caller::Mcp("Codex".into());
    let third = requests.ask(outside).await.unwrap();

    assert_eq!(requests.cancel_turn(TOPIC, 1).await.unwrap(), 1);
    assert_eq!(resolved(first).await, Resolution::Cancelled);
    assert_eq!(row(dir.path(), second.id()).await.status, "pending");
    assert_eq!(row(dir.path(), third.id()).await.status, "pending");
    assert!(requests.cancel(second.id()).await.unwrap());
    assert!(
        !requests.cancel(second.id()).await.unwrap(),
        "already closed"
    );
    assert_eq!(resolved(second).await, Resolution::Cancelled);
}

#[tokio::test]
async fn cancel_turn_returns_once_an_end_shown_elsewhere_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let id = requests.ask(ask()).await.unwrap().id();
    let gate = Arc::new(Notify::new());
    *journal.hold_close.lock().unwrap() = Some(gate.clone());

    // An answer closes the request, then is slow to show its end.
    let answering = tokio::spawn({
        let requests = requests.clone();
        async move { requests.answer(id, pick("Seerr"), ALIX).await }
    });
    tokio::time::timeout(WAIT, async {
        while !journal.holding.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the answer never showed its end");
    let cancelling = tokio::spawn({
        let (requests, journal) = (requests.clone(), journal.clone());
        async move {
            let cancelled = requests.cancel_turn(TOPIC, 1).await.unwrap();
            (cancelled, journal.shown())
        }
    });
    // Time enough for `cancel_turn` to return, were it not waiting for the end.
    tokio::time::sleep(Duration::from_millis(200)).await;
    gate.notify_one();

    let (cancelled, shown) = tokio::time::timeout(WAIT, cancelling)
        .await
        .unwrap()
        .unwrap();
    // The answer won; its end was shown before `cancel_turn` returned, so before the turn's.
    assert_eq!(cancelled, 0);
    assert!(
        matches!(shown.last(), Some(Shown::Closed { id: closed, outcome: Outcome::Answered { .. }, .. }) if *closed == id),
        "{shown:?}"
    );
    assert_eq!(answering.await.unwrap(), Ok(()));
}

#[tokio::test]
async fn closed_request_never_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let id = requests.ask(ask()).await.unwrap().id();
    assert!(requests.cancel(id).await.unwrap());
    assert_eq!(
        requests.answer(id, pick("Seerr"), ALIX).await,
        Err(Refusal::Closed)
    );
    assert_eq!(
        requests.answer(id, Response::Decline, ALIX).await,
        Err(Refusal::Closed)
    );
    assert!(!requests.cancel(id).await.unwrap());
    assert_eq!(requests.cancel_turn(TOPIC, 1).await.unwrap(), 0);
    assert_eq!(requests.expire_due().await.unwrap(), 0);
    let saved = row(dir.path(), id).await;
    assert_eq!(saved.status, "cancelled");
    assert_eq!(saved.response, None);
    // One close, the first.
    assert_eq!(journal.shown().len(), 2);
}

#[tokio::test]
async fn pending_request_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let id = requests.ask(ask()).await.unwrap().id();
    drop(requests);

    let (requests, journal) = open(dir.path()).await;
    // Already shown before the restart: not announced again.
    assert_eq!(journal.shown(), []);
    requests.answer(id, pick("Mealie"), ALIX).await.unwrap();
    assert_eq!(row(dir.path(), id).await.status, "answered");
    assert!(matches!(journal.shown()[0], Shown::Closed { .. }));
}

fn permission() -> Card {
    Card::Permission {
        title: "Lire l'agenda".into(),
        tool: None,
        body: None,
        options: vec![
            PermissionChoice {
                id: "allow-once".into(),
                kind: PermissionKind::AllowOnce,
                label: None,
                detail: None,
            },
            PermissionChoice {
                id: "reject".into(),
                kind: PermissionKind::RejectOnce,
                label: None,
                detail: None,
            },
        ],
        truncated: false,
        replaced: false,
    }
}

#[tokio::test]
async fn restart_expires_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let question = requests.ask(ask()).await.unwrap().id();
    let mut asked = ask();
    asked.card = permission();
    let permission = requests.ask(asked).await.unwrap().id();
    drop(requests);

    // The agent's call that waited on the permission is gone with the process: no answer can
    // reach it any more. A question stays answerable.
    let (requests, journal) = open(dir.path()).await;
    assert_eq!(row(dir.path(), permission).await.status, "expired");
    assert_eq!(
        journal.shown(),
        [Shown::Closed {
            id: permission,
            outcome: Outcome::Expired,
            by: None
        }]
    );
    let allow = Response::Permission {
        choice: "allow-once".into(),
    };
    assert_eq!(
        requests.answer(permission, allow, ALIX).await,
        Err(Refusal::Closed)
    );
    assert_eq!(row(dir.path(), question).await.status, "pending");
    requests
        .answer(question, pick("Mealie"), ALIX)
        .await
        .unwrap();
}

#[tokio::test]
async fn restart_expires_elicitations_and_servers_requests() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let question = requests.ask(ask()).await.unwrap().id();
    // The agent's form: only its call waits on it.
    let agent_form = requests
        .ask(Ask {
            tied: true,
            ..ask()
        })
        .await
        .unwrap()
        .id();
    // An upstream server's form, even one asked without the marker.
    let server_form = requests
        .ask(Ask {
            caller: Caller::Source("github".into()),
            turn: None,
            admin_only: true,
            ..ask()
        })
        .await
        .unwrap()
        .id();
    drop(requests);

    let (requests, journal) = open(dir.path()).await;
    for id in [agent_form, server_form] {
        assert_eq!(row(dir.path(), id).await.status, "expired", "{id}");
        assert_eq!(
            requests.answer(id, pick("Mealie"), ALIX).await,
            Err(Refusal::Closed)
        );
    }
    assert_eq!(
        journal.shown(),
        [
            Shown::Closed {
                id: agent_form,
                outcome: Outcome::Expired,
                by: None
            },
            Shown::Closed {
                id: server_form,
                outcome: Outcome::Expired,
                by: None
            },
        ]
    );
    // A thread's own question, asked through a tool, stays answerable.
    assert_eq!(row(dir.path(), question).await.status, "pending");
    requests
        .answer(question, pick("Mealie"), ALIX)
        .await
        .unwrap();
}

#[tokio::test]
async fn only_a_threads_agent_asks_for_permissions() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    for caller in [Caller::Mcp("Codex".into()), Caller::Source("github".into())] {
        let mut asked = ask();
        asked.card = permission();
        asked.caller = caller;
        let error = requests.ask(asked).await.unwrap_err();
        assert!(
            format!("{error:#}").contains("only a thread's agent"),
            "{error:#}"
        );
    }
    // Nothing was written or shown.
    assert_eq!(journal.shown(), []);
    let db = fronde_db::open(dir.path()).await.unwrap();
    assert!(requests::Entity::find().all(&db).await.unwrap().is_empty());
    // Any thread's agent may.
    let mut asked = ask();
    asked.card = permission();
    asked.caller = Caller::Thread(ThreadId(2));
    requests.ask(asked).await.unwrap();
}

#[tokio::test]
async fn every_card_is_checked_before_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let mut hidden = ask();
    hidden.card = Card::Form {
        message: String::new(),
        fields: vec![Field::Choice {
            key: "q1".into(),
            header: None,
            question: "Laquelle\u{200b} ?".into(),
            options: vec![option("Mealie"), option("Seerr")],
            multi: false,
            other: false,
            required: true,
            note: true,
            default: None,
        }],
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: None,
    };
    let error = requests.ask(hidden).await.unwrap_err();
    assert!(format!("{error:#}").contains("U+200B"), "{error:#}");
    let mut long = ask();
    let mut card = permission();
    if let Card::Permission { title, .. } = &mut card {
        *title = "t".repeat(201);
    }
    long.card = card;
    let error = requests.ask(long).await.unwrap_err();
    assert!(format!("{error:#}").contains("title has 201"), "{error:#}");
    assert_eq!(journal.shown(), []);
}

/// A form with a secret field, as only the hub's integration setup builds one.
fn setup_form() -> Card {
    Card::Form {
        message: "Ajouter l'intégration « calendar ».".into(),
        fields: vec![
            Field::Text {
                key: "events_url".into(),
                title: "events_url".into(),
                description: None,
                placeholder: None,
                format: None,
                min_length: None,
                max_length: None,
                default: None,
                required: true,
            },
            Field::Secret {
                key: "caldav.secret".into(),
                title: "Mot de passe".into(),
                description: None,
                required: true,
            },
        ],
        submit: None,
        truncated: false,
        replaced: false,
        during: Vec::new(),
        url: None,
        body: None,
    }
}

/// A secret field reaches a card only from the hub's own setup form: a `user_ask`, an
/// elicitation or any other ask that does not say so is refused, and so is one for anyone but
/// an admin. Nothing is written for a refused card.
#[tokio::test]
async fn a_secret_field_is_refused_outside_the_hubs_setup() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let refused = |ask: Ask| {
        let requests = requests.clone();
        async move { requests.ask(ask).await.unwrap_err().to_string() }
    };
    // As user_ask asks, and as an agent's or a server's elicitation (tied) asks.
    for tied in [false, true] {
        let error = refused(Ask {
            card: setup_form(),
            tied,
            ..ask()
        })
        .await;
        assert!(error.contains("user_secret"), "{error}");
        let error = refused(Ask {
            card: setup_form(),
            caller: Caller::Source("github".into()),
            admin_only: true,
            tied,
            ..ask()
        })
        .await;
        assert!(error.contains("user_secret"), "{error}");
    }
    let error = refused(Ask {
        card: setup_form(),
        secret_fields: true,
        proposal: None,
        ..ask()
    })
    .await;
    assert!(error.contains("admin only"), "{error}");
    assert!(journal.shown().is_empty(), "{:?}", journal.shown());
    let db = fronde_db::open(dir.path()).await.unwrap();
    assert!(requests::Entity::find().all(&db).await.unwrap().is_empty());
}

/// A setup form's secrets reach its asker only: the row keeps the other answers, never them.
#[tokio::test]
async fn a_forms_secret_reaches_its_asker_only() {
    const CANARY: &str = "canary-setup-secret-51d2";
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let waiter = requests
        .ask(Ask {
            card: setup_form(),
            admin_only: true,
            tied: true,
            secret_fields: true,
            proposal: None,
            ..ask()
        })
        .await
        .unwrap();
    let id = waiter.id();
    let answer = Response::Form {
        values: [
            (
                "events_url".to_owned(),
                fronde_protocol::FieldValue::Text("https://cloud.example/dav/".into()),
            ),
            (
                "caldav.secret".to_owned(),
                fronde_protocol::FieldValue::Secret(fronde_protocol::SecretAnswer {
                    secret: fronde_protocol::SecretValue::new(CANARY.into()),
                }),
            ),
        ]
        .into(),
    };
    requests.answer(id, answer.clone(), ALIX).await.unwrap();
    assert_eq!(resolved(waiter).await, Resolution::Answered(answer));
    let row = row(dir.path(), id).await;
    let stored = serde_json::to_string(&row.response).unwrap();
    assert!(stored.contains("cloud.example"), "{stored}");
    assert!(!stored.contains(CANARY), "{stored}");
    assert!(!format!("{:?}", journal.shown()).contains(CANARY));
    assert_eq!(row.kind, "elicitation", "never answered late");
}

#[tokio::test]
async fn a_card_never_shown_shows_no_end() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    *journal.refuse.lock().unwrap() = true;
    requests.ask(ask()).await.unwrap_err();
    // Cancelled, without a close for a card nobody saw.
    assert_eq!(journal.shown(), []);
    assert_eq!(row(dir.path(), 1).await.status, "cancelled");
}

#[tokio::test]
async fn permission_answer_is_one_of_its_options() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let mut asked = ask();
    asked.card = permission();
    let waiter = requests.ask(asked).await.unwrap();
    let id = waiter.id();
    let refused = requests
        .answer(
            id,
            Response::Permission {
                choice: "allow_always".into(),
            },
            ALIX,
        )
        .await;
    assert!(matches!(refused, Err(Refusal::Invalid(_))), "{refused:?}");
    assert_eq!(row(dir.path(), id).await.status, "pending");
    let allow = Response::Permission {
        choice: "allow-once".into(),
    };
    requests.answer(id, allow.clone(), ALIX).await.unwrap();
    assert_eq!(resolved(waiter).await, Resolution::Answered(allow));
    let saved = row(dir.path(), id).await;
    assert_eq!(saved.kind, "permission");
    assert_eq!(saved.answered_by.as_deref(), Some("alix"));
    assert_eq!(
        saved.response,
        Some(serde_json::json!({"type": "permission", "choice": "allow-once"}))
    );
}

#[tokio::test]
async fn one_unreadable_row_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let good = requests.ask(ask()).await.unwrap().id();
    drop(requests);
    // A row a later version wrote, never shown, with a card this version cannot read. A
    // thread's: an outside client's would expire at start without being read.
    let db = fronde_db::open(dir.path()).await.unwrap();
    let unreadable = requests::ActiveModel {
        topic: Set(TOPIC.into()),
        turn: Set(None),
        caller: Set("thread:1".into()),
        client_request_id: Set(None),
        kind: Set("hologram".into()),
        card: Set(serde_json::json!({"kind": "hologram"})),
        for_user: Set("alix".into()),
        admin_only: Set(false),
        status: Set("pending".into()),
        created_at: Set(chrono::Utc::now()),
        expires_at: Set(Some(chrono::Utc::now() + chrono::Duration::minutes(10))),
        ..Default::default()
    };
    let unreadable = requests::Entity::insert(unreadable)
        .exec(&db)
        .await
        .unwrap()
        .last_insert_id as RequestId;

    let (requests, _) = open(dir.path()).await;
    assert_eq!(row(dir.path(), unreadable).await.status, "cancelled");
    requests.answer(good, pick("Seerr"), ALIX).await.unwrap();
}

/// A request asked before threads was stored as the assistant's: it reads as the main thread's,
/// whose agent the assistant was, and is shown and answered as such.
#[tokio::test]
async fn old_assistant_rows_read_as_thread_one() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()).await);
    let db = fronde_db::open(dir.path()).await.unwrap();
    let old = requests::ActiveModel {
        topic: Set(TOPIC.into()),
        turn: Set(Some(4)),
        caller: Set("assistant".into()),
        client_request_id: Set(None),
        kind: Set("form".into()),
        card: Set(serde_json::to_value(question()).unwrap()),
        for_user: Set("alix".into()),
        admin_only: Set(false),
        status: Set("pending".into()),
        created_at: Set(chrono::Utc::now()),
        expires_at: Set(Some(chrono::Utc::now() + chrono::Duration::minutes(10))),
        ..Default::default()
    };
    let old = requests::Entity::insert(old)
        .exec(&db)
        .await
        .unwrap()
        .last_insert_id as RequestId;

    let (requests, journal) = open(dir.path()).await;
    assert_eq!(
        journal.shown(),
        [Shown::Announced {
            id: old,
            from: None
        }]
    );
    assert_eq!(
        *journal.callers.lock().unwrap(),
        [Caller::Thread(ThreadId::MAIN)]
    );
    requests.answer(old, pick("Seerr"), ALIX).await.unwrap();
    assert_eq!(row(dir.path(), old).await.status, "answered");
    // New rows name the thread.
    let waiter = requests
        .ask(Ask {
            caller: Caller::Thread(ThreadId(2)),
            ..ask()
        })
        .await
        .unwrap();
    assert_eq!(row(dir.path(), waiter.id()).await.caller, "thread:2");
}

/// A caller this version does not know is never read as a thread: its request is cancelled at
/// start, never shown again, and cannot be answered.
#[tokio::test]
async fn unknown_caller_rows_are_cancelled_at_open() {
    let dir = tempfile::tempdir().unwrap();
    drop(open(dir.path()).await);
    let db = fronde_db::open(dir.path()).await.unwrap();
    let unknown = requests::ActiveModel {
        topic: Set(TOPIC.into()),
        turn: Set(Some(4)),
        caller: Set("robot:42".into()),
        client_request_id: Set(None),
        kind: Set("form".into()),
        card: Set(serde_json::to_value(question()).unwrap()),
        for_user: Set("alix".into()),
        admin_only: Set(false),
        status: Set("pending".into()),
        created_at: Set(chrono::Utc::now()),
        expires_at: Set(Some(chrono::Utc::now() + chrono::Duration::minutes(10))),
        ..Default::default()
    };
    let unknown = requests::Entity::insert(unknown)
        .exec(&db)
        .await
        .unwrap()
        .last_insert_id as RequestId;

    let (requests, journal) = open(dir.path()).await;
    assert_eq!(row(dir.path(), unknown).await.status, "cancelled");
    assert!(journal.callers.lock().unwrap().is_empty());
    assert!(
        !journal
            .shown()
            .iter()
            .any(|shown| matches!(shown, Shown::Announced { .. })),
        "{:?}",
        journal.shown()
    );
    assert_eq!(
        requests.answer(unknown, pick("Seerr"), ALIX).await,
        Err(Refusal::Closed)
    );
    assert_eq!(row(dir.path(), unknown).await.status, "cancelled");
}

#[tokio::test]
async fn unannounced_row_is_announced_at_start() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    *journal.refuse.lock().unwrap() = true;
    let error = requests.ask(ask()).await.unwrap_err();
    assert!(format!("{error:#}").contains("disk full"), "{error:#}");
    drop(requests);

    // A crash between the row and its entry: the row is pending and was never shown. A
    // thread's: an outside client's expires at start, its caller gone.
    let db = fronde_db::open(dir.path()).await.unwrap();
    let crashed = requests::ActiveModel {
        topic: Set(TOPIC.into()),
        turn: Set(None),
        caller: Set("thread:1".into()),
        client_request_id: Set(None),
        kind: Set("form".into()),
        card: Set(serde_json::to_value(question()).unwrap()),
        for_user: Set("alix".into()),
        admin_only: Set(false),
        status: Set("pending".into()),
        created_at: Set(chrono::Utc::now()),
        expires_at: Set(Some(chrono::Utc::now() + chrono::Duration::minutes(10))),
        ..Default::default()
    };
    let crashed = requests::Entity::insert(crashed)
        .exec(&db)
        .await
        .unwrap()
        .last_insert_id as RequestId;
    // And one whose time ran out while Fronde was stopped.
    let mut overdue = requests::ActiveModel {
        expires_at: Set(Some(chrono::Utc::now() - chrono::Duration::minutes(1))),
        ..Default::default()
    };
    overdue.topic = Set(TOPIC.into());
    overdue.caller = Set("assistant".into());
    overdue.kind = Set("form".into());
    overdue.card = Set(serde_json::to_value(question()).unwrap());
    overdue.for_user = Set("alix".into());
    overdue.admin_only = Set(false);
    overdue.status = Set("pending".into());
    overdue.created_at = Set(chrono::Utc::now());
    overdue.stream_seq = Set(Some(3));
    let overdue = requests::Entity::insert(overdue)
        .exec(&db)
        .await
        .unwrap()
        .last_insert_id as RequestId;

    let (requests, journal) = open(dir.path()).await;
    let shown = journal.shown();
    assert!(
        shown.contains(&Shown::Announced {
            id: crashed,
            from: None
        }),
        "{shown:?}"
    );
    assert!(
        shown.contains(&Shown::Closed {
            id: overdue,
            outcome: Outcome::Expired,
            by: None
        }),
        "{shown:?}"
    );
    assert_eq!(row(dir.path(), overdue).await.status, "expired");
    assert!(row(dir.path(), crashed).await.stream_seq.is_some());
    requests.answer(crashed, pick("Seerr"), ALIX).await.unwrap();
}

/// Waits until the journal got `count` late answers; they come from a task when an asker drops
/// an answer unread.
async fn until_late(journal: &FakeJournal, count: usize) -> Vec<(ThreadId, String, LateAnswer)> {
    tokio::time::timeout(WAIT, async {
        loop {
            let late = journal.late();
            if late.len() >= count {
                return late;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{count} late answer(s) never came: {:?}", journal.late()))
}

const MEALIE: &str = "Réponse à ta question « Laquelle ? » : Mealie";

/// A thread's question pending when Fronde stops stays open, late; its answer closes it as
/// usual, then goes to the thread's agent as a message.
#[tokio::test]
async fn restart_keeps_questions_answerable() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let waiter = requests.ask(ask()).await.unwrap();
    let id = waiter.id();
    assert!(!requests.is_late(id).await.unwrap(), "its asker waits");
    drop(requests);
    drop(waiter);

    let (requests, journal) = open(dir.path()).await;
    assert_eq!(row(dir.path(), id).await.status, "pending");
    assert!(requests.is_late(id).await.unwrap());
    // Not announced again, and nothing given yet.
    assert_eq!(journal.shown(), []);
    assert_eq!(journal.late(), []);
    requests.answer(id, pick("Mealie"), ALIX).await.unwrap();
    assert_eq!(row(dir.path(), id).await.status, "answered");
    assert!(!requests.is_late(id).await.unwrap(), "closed");
    assert!(matches!(
        journal.shown()[..],
        [Shown::Closed { id: closed, outcome: Outcome::Answered { .. }, .. }] if closed == id
    ));
    let late = journal.late();
    assert_eq!(late.len(), 1, "{late:?}");
    let (thread, topic, answer) = &late[0];
    assert_eq!((*thread, topic.as_str()), (ThreadId::MAIN, TOPIC));
    assert_eq!(answer.request, id);
    assert_eq!(answer.text, MEALIE);
    // A second answer is refused, and gives nothing.
    assert_eq!(
        requests.answer(id, pick("Seerr"), ALIX).await,
        Err(Refusal::Closed)
    );
    assert_eq!(journal.late().len(), 1);

    // A decline is an answer too.
    let id = requests.ask(ask()).await.unwrap().id();
    requests.answer(id, Response::Decline, ALIX).await.unwrap();
    assert_eq!(
        journal.late()[1].2.text,
        "Réponse à ta question « Laquelle ? » : je préfère ne pas répondre."
    );
}

/// An outside client's request pending at a stop expires: nothing can bring it its answer.
#[tokio::test]
async fn outside_caller_requests_expire_on_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, _) = open(dir.path()).await;
    let outside = requests
        .ask(Ask {
            caller: Caller::Mcp("Codex".into()),
            turn: None,
            ..ask()
        })
        .await
        .unwrap()
        .id();
    drop(requests);

    let (requests, journal) = open(dir.path()).await;
    assert_eq!(row(dir.path(), outside).await.status, "expired");
    assert!(!requests.is_late(outside).await.unwrap());
    assert_eq!(
        journal.shown(),
        [Shown::Closed {
            id: outside,
            outcome: Outcome::Expired,
            by: None
        }]
    );
    assert_eq!(
        requests.answer(outside, pick("Mealie"), ALIX).await,
        Err(Refusal::Closed)
    );
    assert_eq!(journal.late(), []);
}

/// The asker gave the call up (its waiter dropped) while the question was pending: the answer
/// goes to the thread's agent as a message, once. The turn's end keeps such a question open;
/// Stop cancels it.
#[tokio::test]
async fn cut_tool_call_answer_is_delivered_late() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let cut = requests.ask(ask()).await.unwrap();
    let id = cut.id();
    let live = requests
        .ask(Ask {
            card: Card::Form {
                message: String::new(),
                fields: vec![Field::Choice {
                    key: "q1".into(),
                    header: None,
                    question: "Encore ?".into(),
                    options: vec![option("Oui"), option("Non")],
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
            },
            ..ask()
        })
        .await
        .unwrap();
    drop(cut);
    assert!(requests.is_late(id).await.unwrap());
    assert!(!requests.is_late(live.id()).await.unwrap());
    // The turn ends: the question still waited on is cancelled, the cut one stays open.
    assert_eq!(requests.end_turn(TOPIC, 1).await.unwrap(), 1);
    assert_eq!(resolved(live).await, Resolution::Cancelled);
    assert_eq!(row(dir.path(), id).await.status, "pending");
    requests.answer(id, pick("Mealie"), ALIX).await.unwrap();
    let late = journal.late();
    assert_eq!(late.len(), 1, "{late:?}");
    assert_eq!(late[0].2.text, MEALIE);

    // Answered while its asker still waits, then dropped unread: given once, late.
    let waiter = requests.ask(ask()).await.unwrap();
    let id = waiter.id();
    requests.answer(id, pick("Seerr"), ALIX).await.unwrap();
    assert_eq!(journal.late().len(), 1, "its asker took it");
    drop(waiter);
    let late = until_late(&journal, 2).await;
    assert_eq!(late[1].2.request, id);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(journal.late().len(), 2);

    // Read by its asker: never given again.
    let waiter = requests.ask(ask()).await.unwrap();
    requests
        .answer(waiter.id(), pick("Mealie"), ALIX)
        .await
        .unwrap();
    assert!(matches!(resolved(waiter).await, Resolution::Answered(_)));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(journal.late().len(), 2);

    // Stop cancels a cut question too.
    let id = requests.ask(ask()).await.unwrap().id();
    assert_eq!(requests.cancel_turn(TOPIC, 1).await.unwrap(), 1);
    assert_eq!(row(dir.path(), id).await.status, "cancelled");
    assert_eq!(journal.late().len(), 2);
}

/// An answer meant for an upstream server, for the agent's own form or permission, or for an
/// outside client never reaches a thread's agent as a message, whether its asker gave up or
/// dropped the answer unread.
#[tokio::test]
async fn late_answer_to_a_server_or_an_elicitation_never_reaches_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (requests, journal) = open(dir.path()).await;
    let asks = [
        // The agent's own form (ACP elicitation).
        Ask {
            tied: true,
            ..ask()
        },
        // An upstream server's form, even one not marked tied.
        Ask {
            caller: Caller::Source("github".into()),
            turn: None,
            admin_only: true,
            ..ask()
        },
        // An outside client's question.
        Ask {
            caller: Caller::Mcp("Codex".into()),
            turn: None,
            ..ask()
        },
    ];
    for asked in asks.clone() {
        // Given up before the answer.
        let id = requests.ask(asked.clone()).await.unwrap().id();
        assert!(!requests.is_late(id).await.unwrap(), "{id}");
        requests.answer(id, pick("Mealie"), ALIX).await.unwrap();
        // Answered, then dropped unread.
        let waiter = requests.ask(asked).await.unwrap();
        requests
            .answer(waiter.id(), Response::Decline, ALIX)
            .await
            .unwrap();
        drop(waiter);
    }
    // The agent's permission.
    let permission = requests
        .ask(Ask {
            card: permission(),
            ..ask()
        })
        .await
        .unwrap();
    let allow = Response::Permission {
        choice: "allow-once".into(),
    };
    requests.answer(permission.id(), allow, ALIX).await.unwrap();
    drop(permission);
    // Their ends are still shown as usual.
    assert_eq!(
        journal
            .shown()
            .iter()
            .filter(|shown| matches!(shown, Shown::Closed { .. }))
            .count(),
        7
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(journal.late(), []);
    // The turn's end cancels the agent's form like any card still waited on: only a thread's
    // own questions stay open, late.
    let form = requests
        .ask(Ask {
            tied: true,
            ..ask()
        })
        .await
        .unwrap()
        .id();
    assert_eq!(requests.end_turn(TOPIC, 1).await.unwrap(), 1);
    assert_eq!(row(dir.path(), form).await.status, "cancelled");
}

mod secrets {
    use super::*;
    use fronde_db::master_key::Backends;
    use fronde_db::secret_store::{EphemeralScope, SecretStore};
    use fronde_protocol::{Keep, Remember, SecretValue};
    use fronde_requests::{CardSecrets, Saved};
    use secrecy::ExposeSecret as _;

    const CANARY: &str = "canary-card-secret-7d1e9b";

    fn card(remember: bool) -> Card {
        Card::Secret {
            label: "Mot de passe Nextcloud".into(),
            reason: "Pour lire ton agenda.".into(),
            placeholder: None,
            url: None,
            origin: None,
            remember: remember.then(|| Remember {
                name: "nextcloud".into(),
                origin: "https://cloud.example".into(),
                replaces: false,
            }),
        }
    }

    fn ask_secret(remember: bool) -> Ask {
        Ask {
            card: card(remember),
            ..ask()
        }
    }

    fn secret(value: &str, keep: Keep) -> Response {
        Response::Secret {
            value: SecretValue::new(value.into()),
            keep,
        }
    }

    struct Bench {
        requests: Arc<Requests>,
        journal: Arc<FakeJournal>,
        secrets: Arc<SecretStore>,
        key_file: std::path::PathBuf,
        dir: tempfile::TempDir,
    }

    async fn bench() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let key_file = dir.path().join("master.key");
        let db = fronde_db::open(&data).await.unwrap();
        let journal = Arc::new(FakeJournal::default());
        let secrets = Arc::new(SecretStore::new(db.clone(), Backends::file(&key_file)));
        let store = CardSecrets::new(secrets.clone());
        let requests = Requests::open_with(db, journal.clone(), Some(store))
            .await
            .unwrap();
        Bench {
            requests,
            journal,
            secrets,
            key_file,
            dir,
        }
    }

    impl Bench {
        fn data(&self) -> std::path::PathBuf {
            self.dir.path().join("data")
        }

        /// No file of the data directory holds `text`: the database, its WAL and shared memory.
        fn assert_on_no_disk(&self, text: &str) {
            let mut scanned = 0;
            for entry in std::fs::read_dir(self.data()).unwrap() {
                let path = entry.unwrap().path();
                let bytes = std::fs::read(&path).unwrap();
                scanned += 1;
                assert!(
                    !bytes
                        .windows(text.len())
                        .any(|window| window == text.as_bytes()),
                    "{} holds the secret",
                    path.display()
                );
            }
            assert!(scanned >= 2, "the database files are missing");
        }
    }

    fn assistant_scope() -> EphemeralScope {
        EphemeralScope {
            topic: TOPIC.into(),
            asker: "thread:1".into(),
        }
    }

    #[tokio::test]
    async fn secret_for_the_conversation_never_leaves_the_store() {
        let bench = bench().await;
        let waiter = bench.requests.ask(ask_secret(false)).await.unwrap();
        let id = waiter.id();
        assert_eq!(row(&bench.data(), id).await.kind, "secret");
        bench
            .requests
            .answer(id, secret(CANARY, Keep::Conversation), ALIX)
            .await
            .unwrap();
        let Resolution::Saved(Saved::Conversation {
            secret_ref,
            expires_at,
            single_use: true,
        }) = resolved(waiter).await
        else {
            panic!("not saved for the conversation");
        };
        assert!(secret_ref.starts_with("sr_"), "{secret_ref}");
        assert!(expires_at > chrono::Utc::now() + chrono::Duration::minutes(59));
        assert_eq!(
            bench.journal.shown().last(),
            Some(&Shown::Closed {
                id,
                outcome: Outcome::Saved {
                    kept: Keep::Conversation,
                    new_key: None,
                },
                by: Some("alix".into()),
            })
        );
        let saved = row(&bench.data(), id).await;
        assert_eq!(saved.status, "answered");
        let response = saved.response.unwrap().to_string();
        assert!(response.contains(r#""kept":"conversation""#), "{response}");
        assert!(!response.contains(CANARY), "{response}");
        bench.assert_on_no_disk(CANARY);

        // Only for the asker in this conversation, once.
        let mut codex = assistant_scope();
        codex.asker = "mcp:Codex".into();
        assert!(bench.secrets.take(&secret_ref, &codex).is_err());
        let value = bench.secrets.take(&secret_ref, &assistant_scope()).unwrap();
        assert_eq!(value.expose_secret(), CANARY);
        assert!(bench.secrets.take(&secret_ref, &assistant_scope()).is_err());
        // Nothing sealed.
        assert!(!bench.key_file.exists());
    }

    #[tokio::test]
    async fn secret_kept_for_origin_is_sealed() {
        let bench = bench().await;
        let waiter = bench.requests.ask(ask_secret(true)).await.unwrap();
        let id = waiter.id();
        bench
            .requests
            .answer(id, secret(CANARY, Keep::Always), ALIX)
            .await
            .unwrap();
        assert_eq!(
            resolved(waiter).await,
            Resolution::Saved(Saved::Stored {
                name: "nextcloud".into(),
                origin: "https://cloud.example".into(),
                expires_at: None,
            })
        );
        assert_eq!(bench.secrets.held_in_memory(), 0);
        bench.assert_on_no_disk(CANARY);
        // Sealed, bound to its origin, and opened by the key made for it.
        let db = fronde_db::open(&bench.data()).await.unwrap();
        let sealed = fronde_db::secrets::load_sealed(&db, fronde_db::secrets::SOURCES)
            .await
            .unwrap();
        assert_eq!(sealed.len(), 1);
        assert_eq!(sealed[0].name, "nextcloud");
        assert_eq!(sealed[0].origin, "https://cloud.example");
        let key = Backends::file(&bench.key_file)
            .load(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sealed[0].open(&key).unwrap().expose_secret(), CANARY);
        let response = row(&bench.data(), id).await.response.unwrap().to_string();
        assert!(response.contains(r#""kept":"stored""#), "{response}");
        assert!(!response.contains(CANARY), "{response}");
        // The card says where the key it made lives; the next secret kept makes none.
        let stored = |new_key| Outcome::Saved {
            kept: Keep::Always,
            new_key,
        };
        assert!(
            matches!(bench.journal.shown().last(), Some(Shown::Closed { outcome, .. }) if *outcome == stored(Some(fronde_protocol::KeyPlace::File)))
        );
        let again = bench.requests.ask(ask_secret(true)).await.unwrap();
        bench
            .requests
            .answer(again.id(), secret("rotated", Keep::Always), ALIX)
            .await
            .unwrap();
        assert!(
            matches!(bench.journal.shown().last(), Some(Shown::Closed { outcome, .. }) if *outcome == stored(None))
        );
    }

    /// 24 hours: held in memory, used as often as needed in its conversation, never on disk.
    #[tokio::test]
    async fn secret_kept_for_a_day_is_reusable() {
        let bench = bench().await;
        let waiter = bench.requests.ask(ask_secret(true)).await.unwrap();
        let id = waiter.id();
        bench
            .requests
            .answer(id, secret(CANARY, Keep::Day), ALIX)
            .await
            .unwrap();
        let Resolution::Saved(Saved::Conversation {
            secret_ref,
            expires_at,
            single_use: false,
        }) = resolved(waiter).await
        else {
            panic!("not kept for the day");
        };
        assert!(expires_at > chrono::Utc::now() + chrono::Duration::hours(23));
        assert!(expires_at <= chrono::Utc::now() + chrono::Duration::hours(24));
        for _ in 0..2 {
            let value = bench.secrets.take(&secret_ref, &assistant_scope()).unwrap();
            assert_eq!(value.expose_secret(), CANARY);
        }
        bench.assert_on_no_disk(CANARY);
        assert!(!bench.key_file.exists());
        assert!(matches!(
            bench.journal.shown().last(),
            Some(Shown::Closed {
                outcome: Outcome::Saved {
                    kept: Keep::Day,
                    ..
                },
                ..
            })
        ));
    }

    /// 30 days: sealed under the card's name and origin, with its expiry.
    #[tokio::test]
    async fn secret_kept_for_a_month_is_sealed_with_an_expiry() {
        let bench = bench().await;
        let waiter = bench.requests.ask(ask_secret(true)).await.unwrap();
        bench
            .requests
            .answer(waiter.id(), secret(CANARY, Keep::Month), ALIX)
            .await
            .unwrap();
        let Resolution::Saved(Saved::Stored {
            expires_at: Some(expires_at),
            ..
        }) = resolved(waiter).await
        else {
            panic!("not stored for a month");
        };
        let left = expires_at - chrono::Utc::now();
        assert!(left <= chrono::Duration::days(30) && left > chrono::Duration::days(29));
        assert_eq!(bench.secrets.held_in_memory(), 0);
        bench.assert_on_no_disk(CANARY);
        let listed = bench.secrets.list().await.unwrap();
        assert_eq!(listed[0].expires_at, Some(expires_at));
    }

    /// A card without `remember` offers no sealed lifetime.
    #[tokio::test]
    async fn a_sealed_lifetime_needs_a_card_that_offers_it() {
        let bench = bench().await;
        let waiter = bench.requests.ask(ask_secret(false)).await.unwrap();
        for keep in [Keep::Month, Keep::Always] {
            assert!(matches!(
                bench
                    .requests
                    .answer(waiter.id(), secret(CANARY, keep), ALIX)
                    .await,
                Err(Refusal::Invalid(_))
            ));
        }
        assert!(!bench.key_file.exists());
    }

    /// A setup keeps its secret under a name only as its card said: a new name, or one it
    /// announced it replaces for that origin. A name stored meanwhile (another card, `fronde
    /// secret set`), or for another origin, is refused and left as it is.
    #[tokio::test]
    async fn keep_secret_replaces_only_what_was_announced() {
        let bench = bench().await;
        let requests = &bench.requests;
        let value = |text: &str| secrecy::SecretString::from(text.to_owned());
        const ORIGIN: &str = "https://cloud.example";
        requests
            .keep_secret("calendar_caldav", ORIGIN, &value("first"), false)
            .await
            .unwrap();
        // Stored meanwhile, not announced: refused.
        let error = requests
            .keep_secret("calendar_caldav", ORIGIN, &value("second"), false)
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("stored meanwhile"),
            "{error:#}"
        );
        // Stored for another origin: refused, even announced.
        for replaces in [false, true] {
            assert!(
                requests
                    .keep_secret(
                        "calendar_caldav",
                        "https://evil.example",
                        &value("x"),
                        replaces
                    )
                    .await
                    .is_err()
            );
        }
        let opened = |key_file: std::path::PathBuf, data: std::path::PathBuf| async move {
            let db = fronde_db::open(&data).await.unwrap();
            let sealed = fronde_db::secrets::load_sealed(&db, fronde_db::secrets::SOURCES)
                .await
                .unwrap();
            let key = Backends::file(&key_file).load(&db).await.unwrap().unwrap();
            sealed
                .iter()
                .map(|s| s.open(&key).unwrap().expose_secret().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            opened(bench.key_file.clone(), bench.data()).await,
            ["first"]
        );
        // Announced for that origin: replaced.
        requests
            .keep_secret("calendar_caldav", ORIGIN, &value("second"), true)
            .await
            .unwrap();
        assert_eq!(
            opened(bench.key_file.clone(), bench.data()).await,
            ["second"]
        );
        // Forgotten only for its own origin.
        assert!(
            !requests
                .forget_secret("calendar_caldav", "https://evil.example")
                .await
                .unwrap()
        );
        assert!(
            requests
                .forget_secret("calendar_caldav", ORIGIN)
                .await
                .unwrap()
        );
        assert_eq!(
            requests.stored_origin("calendar_caldav").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_stored_name_never_moves_to_another_origin() {
        let bench = bench().await;
        let mut elsewhere = ask_secret(true);
        elsewhere.card = Card::Secret {
            label: "Mot de passe".into(),
            reason: "Pour un autre site.".into(),
            placeholder: None,
            url: None,
            origin: None,
            remember: Some(Remember {
                name: "nextcloud".into(),
                origin: "https://other.example".into(),
                replaces: false,
            }),
        };
        let first = bench.requests.ask(ask_secret(true)).await.unwrap();
        bench
            .requests
            .answer(first.id(), secret("first-value", Keep::Always), ALIX)
            .await
            .unwrap();
        let second = bench.requests.ask(elsewhere).await.unwrap();
        let refusal = bench
            .requests
            .answer(second.id(), secret(CANARY, Keep::Always), ALIX)
            .await
            .unwrap_err();
        assert!(
            refusal
                .to_string()
                .contains("est déjà gardé pour https://cloud.example"),
            "{refusal}"
        );
        assert_eq!(
            bench.requests.stored_origin("nextcloud").await.unwrap(),
            Some("https://cloud.example".into())
        );
        assert_eq!(row(&bench.data(), second.id()).await.status, "pending");
    }

    #[tokio::test]
    async fn a_secret_is_kept_once_whatever_answers_twice() {
        let bench = bench().await;
        let mut first = ask_secret(false);
        first.client_request_id = Some("token".into());
        let waiter = bench.requests.ask(first.clone()).await.unwrap();
        let id = waiter.id();
        let (a, b) = tokio::join!(
            bench
                .requests
                .answer(id, secret(CANARY, Keep::Conversation), ALIX),
            bench
                .requests
                .answer(id, secret("other", Keep::Conversation), ALIX),
        );
        assert!(a.is_ok() != b.is_ok(), "{a:?} {b:?}");
        assert_eq!(a.err().or(b.err()), Some(Refusal::Closed));
        assert_eq!(bench.secrets.held_in_memory(), 1);
        let saved = resolved(waiter).await;
        // A retry in the same turn learns where it was kept, from the row.
        let retry = bench.requests.ask(first).await.unwrap();
        assert_eq!(retry.id(), id);
        assert_eq!(resolved(retry).await, saved);
    }

    /// A secret card answered once nobody waits gives its reference to the thread's agent as a
    /// message, never the value.
    #[tokio::test]
    async fn late_secret_answer_gives_the_reference() {
        let bench = bench().await;
        let id = bench.requests.ask(ask_secret(false)).await.unwrap().id();
        assert!(bench.requests.is_late(id).await.unwrap());
        bench
            .requests
            .answer(id, secret(CANARY, Keep::Conversation), ALIX)
            .await
            .unwrap();
        let late = bench.journal.late();
        assert_eq!(late.len(), 1, "{late:?}");
        let answer = &late[0].2;
        let reference = answer
            .text
            .strip_prefix("Secret enregistré : secret_ref ")
            .and_then(|rest| rest.strip_suffix(" (pour cette conversation)"))
            .unwrap_or_else(|| panic!("{}", answer.text));
        assert!(reference.starts_with("sr_"), "{reference}");
        assert!(!format!("{answer:?}").contains(CANARY));
        // The reference works for the thread that asked, once.
        let value = bench.secrets.take(reference, &assistant_scope()).unwrap();
        assert_eq!(value.expose_secret(), CANARY);
    }

    #[tokio::test]
    async fn a_secret_answer_without_a_store_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (requests, _journal) = open(dir.path()).await;
        let waiter = requests.ask(ask_secret(false)).await.unwrap();
        assert_eq!(
            requests
                .answer(waiter.id(), secret(CANARY, Keep::Conversation), ALIX)
                .await,
            Err(Refusal::Failed)
        );
        assert_eq!(row(dir.path(), waiter.id()).await.status, "pending");
    }

    /// A person's provider sign-in is never kept, replaced or removed from a card: not a card
    /// asking to keep it under an account's stored name or for Claude's origin, not a card that
    /// asked before the name was an account's (answered after a restart), not a setup's
    /// `keep_secret` or `forget_secret`.
    #[tokio::test]
    async fn account_tokens_are_never_written_from_a_card() {
        const CLAUDE: &str = "https://api.anthropic.com";
        let bench = bench().await;
        // Asked while `nextcloud` was nobody's sign-in; still pending at the restart.
        let early = bench.requests.ask(ask_secret(true)).await.unwrap().id();
        let db = fronde_db::open(&bench.data()).await.unwrap();
        let store = CardSecrets::new(bench.secrets.clone())
            .reserving(["nextcloud".to_owned()], [CLAUDE.to_owned()]);
        let requests = Requests::open_with(db, bench.journal.clone(), Some(store))
            .await
            .unwrap();
        assert!(requests.reserved("nextcloud", "https://cloud.example"));
        assert!(requests.reserved("anything", CLAUDE));
        assert!(!requests.reserved("anything", "https://cloud.example"));

        let refused = requests
            .answer(early, secret(CANARY, Keep::Always), ALIX)
            .await
            .unwrap_err();
        assert!(
            refused.to_string().contains("jeton de connexion"),
            "{refused}"
        );
        assert_eq!(requests.stored_origin("nextcloud").await.unwrap(), None);
        // For the conversation it is still taken.
        requests
            .answer(early, secret(CANARY, Keep::Conversation), ALIX)
            .await
            .unwrap();

        for remember in [
            Remember {
                name: "nextcloud".into(),
                origin: "https://cloud.example".into(),
                replaces: false,
            },
            Remember {
                name: "claude_marie".into(),
                origin: CLAUDE.into(),
                replaces: false,
            },
        ] {
            let mut ask = ask_secret(true);
            let Card::Secret { remember: kept, .. } = &mut ask.card else {
                unreachable!()
            };
            *kept = Some(remember);
            let error = requests.ask(ask).await.unwrap_err().to_string();
            assert!(error.contains("account's sign-in"), "{error}");
        }

        let value = secrecy::SecretString::from(CANARY);
        for (name, origin) in [
            ("nextcloud", "https://cloud.example"),
            ("claude_marie", CLAUDE),
        ] {
            assert!(
                requests
                    .keep_secret(name, origin, &value, true)
                    .await
                    .is_err()
            );
            assert!(requests.forget_secret(name, origin).await.is_err());
            assert_eq!(requests.stored_origin(name).await.unwrap(), None);
        }
    }
}

#[derive(Default)]
struct ProposalRecorder(Mutex<Vec<serde_json::Value>>);

#[async_trait]
impl fronde_requests::ProposalHandler for ProposalRecorder {
    async fn apply(&self, change: serde_json::Value) -> Result<serde_json::Value, String> {
        self.0.lock().unwrap().push(change);
        Ok(serde_json::json!({"status": "applied"}))
    }
}

#[tokio::test]
async fn proposals_survive_turn_end_and_restart_but_expire() {
    let directory = tempfile::tempdir().unwrap();
    let (requests, _) = open(directory.path()).await;
    let proposal = |caller, timeout| Ask {
        caller,
        timeout,
        card: Card::Form {
            message: "MEMORY.md".into(),
            fields: Vec::new(),
            submit: Some("Approuver".into()),
            truncated: false,
            replaced: false,
            during: Vec::new(),
            url: None,
            body: Some("+ A fact".into()),
        },
        proposal: Some(serde_json::json!("change")),
        ..ask()
    };
    let waiter = requests
        .ask(proposal(Caller::Thread(ThreadId::MAIN), WAIT))
        .await
        .unwrap();
    let id = waiter.id();
    drop(waiter);
    assert_eq!(requests.end_turn(TOPIC, 1).await.unwrap(), 0);
    let outside = requests
        .ask(proposal(Caller::Mcp("shell".into()), WAIT))
        .await
        .unwrap()
        .id();
    let expired = requests
        .ask(proposal(Caller::Thread(ThreadId::MAIN), Duration::ZERO))
        .await
        .unwrap();
    let expired_id = expired.id();
    assert_eq!(expired.wait().await, Resolution::Expired);
    drop(requests);

    let (requests, journal) = open(directory.path()).await;
    let recorder = Arc::new(ProposalRecorder::default());
    requests.set_proposal_handler(recorder.clone());
    let approve = || Response::Form {
        values: Default::default(),
    };
    assert_eq!(
        requests.answer(expired_id, approve(), ALIX).await,
        Err(Refusal::Closed)
    );
    requests.answer(id, approve(), ALIX).await.unwrap();
    assert_eq!(
        requests.answer(id, approve(), ALIX).await,
        Err(Refusal::Closed)
    );
    requests.answer(outside, approve(), ALIX).await.unwrap();
    assert!(journal.late().is_empty());
    assert_eq!(
        *recorder.0.lock().unwrap(),
        [serde_json::json!("change"), serde_json::json!("change")]
    );
}
