//! Exercise the real path from the personal profile to an active chat's MCP call.
use super::*;
use fronde_agent::fake::FAKE_MODELS;
use fronde_protocol::team::ModelChoice;
use serde_json::{Value, json};

#[tokio::test]
async fn the_owners_saved_preference_reaches_the_next_chat_delegation() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path(), true);
    let step = |model: &str| {
        vec![vec![ModelChoice {
            provider: "claude".into(),
            model: model.into(),
            model_prefix: None,
        }]]
    };
    cfg.threads.team.implement = step(FAKE_MODELS[0]);
    cfg.threads.team.review = step(FAKE_MODELS[1]);

    let gate = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let (parent, seen) = fake_connector_with(FakeScript {
        updates: vec![text_chunk("Delegate")],
        pause: Some((0, gate.clone())),
        paused: Some(paused.clone()),
        ..Default::default()
    });
    let worker = |answer| {
        fake_connector_with(FakeScript {
            models: true,
            updates: vec![text_chunk(answer)],
            ..Default::default()
        })
        .0
    };
    // A long author answer must not push the finding out of the parent’s bounded reply.
    let long_answer = "x".repeat(fronde_protocol::MAX_ANSWER + 1);
    let author = worker(&long_answer);
    let review = worker("REJECT\nMissing the last row.");
    let starts = Arc::new(Mutex::new(Vec::new()));
    let connector: Connector = Arc::new({
        let starts = starts.clone();
        move |spec, resume, events| {
            if spec.thread == ThreadId::MAIN {
                return parent(spec, resume, events);
            }
            let mut starts = starts.lock().unwrap();
            if spec.read_only_workspace {
                starts.push("review");
                review(spec, resume, events)
            } else {
                starts.push("author");
                std::fs::write(spec.cwd.join("result.txt"), starts.len().to_string()).unwrap();
                author(spec, resume, events)
            }
        }
    });
    let addr = start_with(cfg, connector, &site(dir.path())).await;
    let cookie = sign_in(addr).await;
    let mut socket = open_chat(addr, &cookie).await;
    hello(&mut socket, 0, None).await;
    say(
        &mut socket,
        ClientMsg::Send {
            text: "Write".into(),
            thread: None,
            attachments: Vec::new(),
        },
    )
    .await;
    timeout(WAIT, paused.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let spec = seen.lock().unwrap().take().unwrap();
    let agent = mcp_client(
        addr,
        secrecy::ExposeSecret::expose_secret(&spec.hub_token),
        "agent",
    )
    .await;
    for (choice, attempts) in [("stop", 1), ("node", 2)] {
        let response = client()
            .post(format!("http://{addr}/auth/settings/delegated-work"))
            .header(ORIGIN, format!("http://{addr}"))
            .header(COOKIE, &cookie)
            .json(&json!({"on_rejection":choice}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 204);
        let task = json!({"task":"Write the result.", "kind":"implement", "wait":true});
        let answer = timeout(
            WAIT,
            agent.peer().call_tool(
                rmcp::model::CallToolRequestParams::new("threads_start")
                    .with_arguments(task.as_object().unwrap().clone()),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        let rmcp::model::ContentBlock::Text(text) = &answer.content[0] else {
            panic!("no result")
        };
        let report: Value = serde_json::from_str(&text.text).unwrap();
        assert_eq!(report["result"]["outcome"], "error", "{report}");
        assert_eq!(report["result"]["truncated"], true);
        let summary = report["result"]["answer"].as_str().unwrap();
        if choice == "stop" {
            assert_eq!(summary.matches("Missing the last row.").count(), 1);
        } else {
            assert!(summary.starts_with("Review rejected the changes.\n\nResult from"));
        }
        let actual = std::mem::take(&mut *starts.lock().unwrap());
        assert_eq!(actual, ["author", "review"].repeat(attempts), "{choice}");
    }
    gate.notify_one();
}
