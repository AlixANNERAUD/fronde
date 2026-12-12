//! A real chat approval, through MCP and the WebSocket, then a local dry run from Settings.
use super::*;
use serde_json::{Value, json};

type Agent = rmcp::service::RunningService<rmcp::RoleClient, rmcp::model::ClientConfig>;

const RUN: &str = "/auth/settings/routines/preview";

async fn preview(addr: SocketAddr, cookie: &str, body: Value) -> reqwest::Response {
    client()
        .post(format!("http://{addr}{RUN}"))
        .header(ORIGIN, format!("http://{addr}"))
        .header(COOKIE, cookie)
        .json(&body)
        .send()
        .await
        .unwrap()
}

async fn settings(addr: SocketAddr, cookie: &str) -> Value {
    get(addr, "/auth/settings", Some(cookie))
        .await
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn only_the_owner_can_preview_a_saved_revision_with_fresh_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let gate = Arc::new(Notify::new());
    let paused = Arc::new(tokio::sync::Semaphore::new(0));
    let (connector, seen) = fake_connector_with(FakeScript {
        updates: vec![text_chunk("Rapprochement terminé."), text_chunk(" Voilà.")],
        pause: Some((1, gate.clone())),
        paused: Some(paused.clone()),
        ..FakeScript::default()
    });
    let addr = start_with(config(dir.path(), true), connector, &site(dir.path())).await;
    let cookie = sign_in(addr).await;
    let fresh = |revision: &Value| {
        json!({
            "revision": revision, "left": ["A", "B", "B", "C", "D"],
            "right": ["a", "B", "D", "E"]
        })
    };
    assert_eq!(settings(addr, &cookie).await["routines"], json!([]));
    let unknown = json!("d01b974d-a8ee-4371-b5c4-ca00281da382");
    assert_eq!(preview(addr, &cookie, fresh(&unknown)).await.status(), 404);

    let mut socket = open_chat(addr, &cookie).await;
    hello(&mut socket, 0, None).await;
    say(
        &mut socket,
        ClientMsg::Send {
            text: "Garde cette comparaison en routine".into(),
            thread: None,
            attachments: Vec::new(),
        },
    )
    .await;
    let token = || {
        timeout(WAIT, async {
            // The spec is set on connect, before the turn starts. Wait for the prompt.
            paused.acquire().await.unwrap().forget();
            let spec = seen.lock().unwrap().take().unwrap();
            secrecy::ExposeSecret::expose_secret(&spec.hub_token).to_owned()
        })
    };
    let agent = mcp_client(addr, &token().await.unwrap(), "agent").await;
    let propose = |agent: &Agent, title: &'static str, mode: &'static str| {
        let peer = agent.peer().clone();
        tokio::spawn(async move {
            let args = json!({"name":"routine_propose", "arguments": {
                "title":title, "left":"Paiements", "right":"Justificatifs", "matching":mode
            }});
            let result = peer
                .call_tool(
                    rmcp::model::CallToolRequestParams::new("use_tool")
                        .with_arguments(args.as_object().unwrap().clone()),
                )
                .await
                .unwrap();
            let rmcp::model::ContentBlock::Text(text) = &result.content[0] else {
                panic!("no result")
            };
            serde_json::from_str::<Value>(&text.text).unwrap()
        })
    };
    let approve = |id| ClientMsg::Answer {
        id,
        response: Response::Form {
            values: Default::default(),
        },
    };
    let declined = propose(&agent, "Rapprochement", "exact");
    let (id, _) = next_request(&mut socket).await;
    say(
        &mut socket,
        ClientMsg::Answer {
            id,
            response: Response::Decline,
        },
    )
    .await;
    assert_eq!(
        timeout(WAIT, declined).await.unwrap().unwrap()["result"]["status"],
        "declined"
    );
    assert_eq!(settings(addr, &cookie).await["routines"], json!([]));

    let mut revisions = Vec::new();
    for (index, mode) in ["exact", "ignore_ascii_case"].into_iter().enumerate() {
        let saving = propose(&agent, "Rapprochement", mode);
        let (id, _) = next_request(&mut socket).await;
        assert_eq!(
            settings(addr, &cookie).await["routines"]
                .as_array()
                .unwrap()
                .len(),
            index
        );
        say(&mut socket, approve(id)).await;
        let answer = timeout(WAIT, saving).await.unwrap().unwrap();
        assert_eq!(answer["result"]["status"], "saved", "{answer}");
        let view = settings(addr, &cookie).await;
        assert_eq!(view["schedules"], json!([]));
        let newest = &view["routines"][0];
        assert_eq!(newest["title"], "Rapprochement");
        assert_eq!(newest["version"], index + 1);
        assert_eq!(newest["matching"], mode);
        revisions.push(newest["revision"].clone());
    }
    assert_ne!(revisions[0], revisions[1]);
    let before = settings(addr, &cookie).await;
    let response = preview(addr, &cookie, fresh(&revisions[0])).await;
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let run: Value = response.json().await.unwrap();
    assert_eq!(
        run,
        json!({"matched":[[5,3]], "left_only":[1,4], "right_only":[1,4],
        "ambiguous_left":[2,3], "ambiguous_right":[2]})
    );
    let second: Value = preview(addr, &cookie, fresh(&revisions[1]))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(second["matched"], json!([[1, 1], [5, 3]]));
    let another = json!({"revision":revisions[1],"left":["new"],"right":["other"]});
    let again: Value = preview(addr, &cookie, another.clone())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(again["matched"], json!([]));
    assert!(!again.to_string().contains("other"));
    assert_eq!(preview(addr, FORGED, another.clone()).await.status(), 303);
    assert_eq!(
        settings(addr, &cookie).await["routines"],
        before["routines"]
    );
    for (length, status) in [(129, 400), (256 * 1024, 413)] {
        let mut malformed = another.clone();
        let data = "x".repeat(length);
        malformed["left"] = json!([data]);
        let failed = preview(addr, &cookie, malformed).await;
        assert_eq!(failed.status(), status);
        assert!(!failed.text().await.unwrap().contains(&data));
    }
    let mut spoof = another;
    spoof["approved"] = json!(true);
    assert_eq!(preview(addr, &cookie, spoof).await.status(), 400);

    let elsewhere = tempfile::tempdir().unwrap();
    let (second_addr, _) = start(elsewhere.path()).await;
    let second_cookie = sign_in(second_addr).await;
    assert_eq!(
        preview(second_addr, &second_cookie, fresh(&revisions[1]))
            .await
            .status(),
        404
    );
    // A sub-agent cannot discover which recipe the owner saved by guessing its labels.
    let task = json!({"task": "Check the example."});
    let started = agent
        .peer()
        .call_tool(
            rmcp::model::CallToolRequestParams::new("threads_start")
                .with_arguments(task.as_object().unwrap().clone()),
        )
        .await
        .unwrap();
    let rmcp::model::ContentBlock::Text(text) = &started.content[0] else {
        panic!("no result")
    };
    assert!(text.text.contains("\"thread\""), "{}", text.text);
    let child = mcp_client(addr, &token().await.unwrap(), "child").await;
    let probe = |name| timeout(WAIT, propose(&child, name, "ignore_ascii_case"));
    let known = probe("Rapprochement").await.unwrap().unwrap();
    let unknown = probe("Unknown").await.unwrap().unwrap();
    assert!(known["error"].is_string());
    assert_eq!(known, unknown);
    gate.notify_waiters();
}

#[tokio::test]
async fn no_private_routines_when_the_node_cannot_authenticate_its_owner() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = config(dir.path(), true);
    let web = cfg.web.as_mut().unwrap();
    web.auth = Some(fronde_hub::config::WebAuthentication::Disabled);
    web.password = None;
    let addr = start_with(cfg, fake_connector().0, &site(dir.path())).await;
    assert!(settings(addr, FORGED).await.get("routines").is_none());
    assert_eq!(preview(addr, FORGED, json!({})).await.status(), 403);
}
