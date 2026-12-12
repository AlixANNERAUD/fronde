use super::*;
use fronde_protocol::{Card, Outcome, Response, ThreadId};
use fronde_requests::{Journal, Redactor, Requests};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

struct Cards(mpsc::UnboundedSender<u64>, Arc<AtomicBool>);

#[async_trait::async_trait]
impl Journal for Cards {
    async fn redactor(&self, _: &Caller) -> Redactor {
        let held = self.1.load(Ordering::SeqCst);
        Box::new(move |text| {
            let redacted = text.replace("held-label", "<secret>");
            if held {
                redacted.replace("newly-held", "<secret>")
            } else {
                redacted
            }
        })
    }

    async fn announce(&self, _: &str, id: u64, _: &Card, _: &Caller) -> anyhow::Result<u64> {
        self.0.send(id)?;
        Ok(id)
    }

    async fn close(&self, _: &str, _: u64, _: &Outcome, _: Option<&str>) -> anyhow::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn saving_is_bound_to_the_owner_and_revision_shown_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let (send, mut shown) = mpsc::unbounded_channel();
    let held = Arc::new(AtomicBool::new(false));
    let requests = Requests::open(db.clone(), Arc::new(Cards(send, held.clone())))
        .await
        .unwrap();
    let asking = Asking {
        requests: requests.clone(),
        threads: None,
    };
    let context = CallContext {
        caller: Caller::Thread(ThreadId::MAIN),
        topic: "main".into(),
        turn: Some(1),
        cancelled: Default::default(),
    };
    let propose = |right: &str| {
        let recipe = Recipe {
            title: "Monthly".into(),
            left: "Payments".into(),
            right: right.into(),
            matching: Matching::Exact,
        };
        let (db, asking, context) = (db.clone(), asking.clone(), context.clone());
        tokio::spawn(async move {
            super::propose(&db, "owner", &asking, &context, recipe)
                .await
                .unwrap()
        })
    };
    let answer = |id, owner| {
        requests.answer(
            id,
            Response::Form {
                values: Default::default(),
            },
            owner,
        )
    };

    tokio::time::timeout(Duration::from_secs(10), async {
        for label in ["held-label", "Pay\nments", "Payments", " ", "trailing "] {
            let out = propose(label).await.unwrap();
            assert!(out.is_error && !out.to_text().contains("held-label"));
        }
        assert!(shown.try_recv().is_err());

        let changed = propose("newly-held");
        let id = shown.recv().await.unwrap();
        held.store(true, Ordering::SeqCst);
        answer(id, "owner").await.unwrap();
        assert!(changed.await.unwrap().is_error);
        assert!(list(&db, "owner").await.unwrap().is_empty());

        // The timer may not have closed an expired card by the time the answer arrives.
        let expired = propose("Receipts");
        let id = shown.recv().await.unwrap();
        use sea_orm::{ActiveModelTrait, Set};
        fronde_entity::requests::ActiveModel {
            id: Set(id.try_into().unwrap()),
            expires_at: Set(Some(chrono::Utc::now() - chrono::Duration::minutes(1))),
            ..Default::default()
        }
        .update(&db)
        .await
        .unwrap();
        let _ = answer(id, "owner").await;
        requests.expire_due().await.unwrap();
        let out = expired.await.unwrap();
        assert!(out.is_error || out.value["status"] == "expired");
        assert!(list(&db, "owner").await.unwrap().is_empty());

        let wrong = propose("Receipts");
        let id = shown.recv().await.unwrap();
        answer(id, "other").await.unwrap();
        assert!(wrong.await.unwrap().is_error);
        assert!(list(&db, "owner").await.unwrap().is_empty());

        let stale = propose("Invoices");
        let stale_id = shown.recv().await.unwrap();
        let saved = propose("Receipts");
        let approved = shown.recv().await.unwrap();
        answer(approved, "owner").await.unwrap();
        assert_eq!(
            saved.await.unwrap().value,
            json!({"status":"saved", "version":1})
        );
        assert!(answer(approved, "owner").await.is_err());
        answer(stale_id, "owner").await.unwrap();
        assert!(stale.await.unwrap().is_error);
        assert!(propose("Receipts").await.unwrap().is_error);
        assert!(shown.try_recv().is_err());
    })
    .await
    .unwrap();
    let reopened = fronde_db::open(dir.path()).await.unwrap();
    let versions = list(&reopened, "owner").await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].recipe.right, "Receipts");
    assert!(list(&reopened, "other").await.unwrap().is_empty());
}

#[tokio::test]
async fn malformed_arguments_cannot_echo_a_secret_in_a_tool_error() {
    let dir = tempfile::tempdir().unwrap();
    let db = fronde_db::open(dir.path()).await.unwrap();
    let (send, _) = mpsc::unbounded_channel();
    let requests = Requests::open(db.clone(), Arc::new(Cards(send, Arc::default())))
        .await
        .unwrap();
    let (def, handler) = tool(
        db,
        "owner".into(),
        Asking {
            requests,
            threads: None,
        },
    );
    assert!(def.deferred);
    for field in ["title", "left", "right", "matching"] {
        assert!(def.input_schema["properties"].get(field).is_some());
    }
    let context = CallContext {
        caller: Caller::Mcp("client".into()),
        topic: "main".into(),
        turn: None,
        cancelled: Default::default(),
    };
    let valid =
        json!({"title":"Monthly", "left":"Payments", "right":"Receipts", "matching":"exact"});
    assert!(handler.call_as(&context, valid.clone()).await.is_error);
    let unverified = CallContext {
        caller: Caller::Thread(ThreadId::MAIN),
        turn: Some(1),
        ..context.clone()
    };
    assert!(handler.call_as(&unverified, valid).await.is_error);
    for arg in [
        json!({"title":"Monthly", "left":"Payments", "right":"Receipts", "matching":"held-label"}),
        json!({"held-label":true}),
    ] {
        let out = handler.call_as(&context, arg).await;
        assert!(out.is_error && !out.to_text().contains("held-label"));
    }
}

#[test]
fn duplicates_never_pair_and_case_folding_is_ascii_only() {
    let revision = Uuid::new_v4().to_string();
    let version = Revision {
        revision: revision.clone(),
        version: 1,
        recipe: Recipe {
            title: "Test".into(),
            left: "Payments".into(),
            right: "Receipts".into(),
            matching: Matching::IgnoreAsciiCase,
        },
    };
    let inputs = Inputs {
        revision,
        left: ["B", "a", "É", "C", "c"].map(String::from).into(),
        right: ["A", "A", "b", "é", "x", "X"].map(String::from).into(),
    };
    let report = inputs.preview(&[version]).unwrap();
    assert_eq!(report.matched, [(1, 3)]);
    assert_eq!(report.left_only, [3]);
    assert_eq!(report.right_only, [4]);
    assert_eq!(report.ambiguous_left, [2, 4, 5]);
    assert_eq!(report.ambiguous_right, [1, 2, 5, 6]);
}

#[test]
fn preview_requires_bounded_fresh_references_and_rejects_extra_instructions() {
    let request = |left: Vec<String>| Inputs {
        revision: Uuid::new_v4().to_string(),
        left,
        right: vec!["ok".into()],
    };
    assert!(request(vec!["é".repeat(64); 500]).valid());
    for refs in [
        vec![],
        vec!["x".into(); 501],
        vec!["é".repeat(65)],
        vec![String::new()],
        vec!["hidden\u{202E}".into()],
        vec!["a\nb".into()],
        vec![" x".into()],
    ] {
        assert!(!request(refs).valid());
    }
    assert!(
        serde_json::from_value::<Inputs>(json!({
            "revision":"x", "left":["A"], "right":["B"], "execute":true
        }))
        .is_err()
    );
}

#[test]
fn cannot_register_routines_on_a_node_with_an_outbound_relay() {
    let config = |extra: &str| {
        toml::from_str::<Config>(&format!(
        "[server]\ntoken = {{ env = 'TOKEN' }}\n[data]\ndir = '/tmp/fake'\ntimezone = 'UTC'\n[web]\npassword = {{ env = 'PASS' }}\n{extra}"
    )).unwrap()
    };
    assert!(enabled(&config("")));
    assert!(!enabled(&config(
        "[central]\nurl = 'https://central.example'\ntoken = { env = 'CENTRAL' }"
    )));
    assert!(!enabled(&config(
        "[links.other]\nroutes = ['https://peer.example']\ntoken = { env = 'PEER' }"
    )));
}
