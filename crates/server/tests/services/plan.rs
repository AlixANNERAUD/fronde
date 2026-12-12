//! A real WASI script, a temporary node and synthetic, already-read records.
use super::*;
use fronde_hub::services::CheckOwnerTurn;
use fronde_wasm::{ComponentHost, PythonSource};
use std::sync::atomic::{AtomicU64, Ordering};

const TOOL: &str = "code_run_python_plan";
const NODE: &str = "69e2d164-6f7a-48d0-8d55-7bf5bc9bb8d7";
const TARGET: &str = "services/firefly/books.example/PATCH/transactions/{id}";
const REFERENCE: &str = "services/paperless/archive.example/GET/documents/{id}";
const THREAD: ThreadId = ThreadId(21);

async fn setup() -> Bench {
    setup_with_turn_check(Arc::new(|thread, turn| {
        Box::pin(async move { thread == THREAD && turn == 1 })
    }))
    .await
}

async fn setup_with_turn_check(check: CheckOwnerTurn) -> Bench {
    let bench = Bench::new().await;
    for (service, authority, policy, document) in [
        (
            "firefly",
            "books.example",
            "lease",
            json!({
                "openapi": "3.1.0", "paths": {
                    "/transactions/{id}": {"patch": {"description": CREDENTIAL}, "delete": {}},
                    "/../danger/{id}": {"patch": {}}
                }
            }),
        ),
        (
            "paperless",
            "archive.example",
            "read_only",
            json!({
                "openapi": "3.1.0", "paths": {"/documents/{id}": {"get": {}, "patch": {}}}
            }),
        ),
    ] {
        bench
            .add(service, &format!("https://{authority}"), policy, "direct")
            .await;
        let result = output(bench.call(
            Bench::outside(),
            "services_schema",
            json!({"service":service, "authority":authority, "document":document}),
        ))
        .await;
        assert!(!result.is_error, "{}", result.to_text());
    }
    let python = PythonSource::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python"),
        "Europe/Paris",
        ComponentHost::new().unwrap(),
    );
    let python = python.with_planner(bench.hub.db.clone(), NODE.to_owned(), check);
    bench.hub.sources.start(Arc::new(python)).await.unwrap();
    bench
}

fn args(code: &str) -> Value {
    json!({
        "code": code,
        "target_operation": TARGET,
        "reference_operation": REFERENCE,
        "targets": [
            {"id": 41, "version": 4, "facts": [1250, 7]},
            {"id": 42, "version": 5, "facts": [2200, 8]}
        ],
        "references": [
            {"id": 91, "version": 9, "facts": [1250, 7]},
            {"id": 92, "version": 2, "facts": [2200, 8]}
        ]
    })
}

async fn plan(bench: &Bench, arguments: Value) -> ToolOutput {
    output(bench.call(
        Caller::Thread(THREAD),
        "use_tool",
        json!({"name": TOOL, "arguments":arguments}),
    ))
    .await
}

#[tokio::test]
async fn preview_joins_scoped_status_and_snapshots_without_spending_an_existing_lease() {
    let mut bench = setup().await;
    let db = &bench.hub.db;
    let prior = journal::start(
        db,
        Some(THREAD.0),
        "firefly",
        "PATCH",
        "books.example",
        "/transactions/41",
    )
    .await
    .unwrap();
    journal::finish(db, prior, 200, CREDENTIAL.into(), COOKIE.into())
        .await
        .unwrap();
    journal::open_lease(db, "firefly", THREAD.0, 1, Utc::now())
        .await
        .unwrap();

    let mut input = args(
        r#"
assert TZ.key == "UTC"
assert sorted(data) == ["references", "targets"]
assert data["targets"][0] == {"id": 41, "facts": [1250, 7], "status": 200}
assert data["references"][0] == {"id": 91, "facts": [1250, 7]}
print("not part of the preview")
[[a["id"], b["id"]] for a in data["targets"] for b in data["references"]
 if a.get("status") is None and a["facts"] == b["facts"]]
"#,
    );
    input["targets"][0]["previous_write"] = json!(prior);
    let result = plan(&bench, input.clone()).await;
    assert!(!result.is_error, "{}", result.to_text());
    assert_eq!(
        result.value,
        json!({
            "dry_run":true, "approved":false, "node_id":NODE, "thread_id":21, "turn":1,
            "target_operation":TARGET, "reference_operation":REFERENCE,
            "matches":[{"target":42,"target_version":5,"reference":92,"reference_version":2}]
        })
    );
    assert!(!result.to_text().contains(CREDENTIAL));
    assert!(!result.to_text().contains(COOKIE));
    input["targets"][1]["version"] = json!(6);
    let repeated = plan(&bench, input.clone()).await;
    input["targets"][1]["previous_write"] = json!(prior);
    assert!(plan(&bench, input).await.is_error);
    assert_eq!(repeated.value["matches"][0]["target_version"], 6);
    assert_eq!(repeated.value["approved"], false);
    assert_eq!(
        journal::check_write(db, "firefly", Some(21), Utc::now())
            .await
            .unwrap(),
        journal::WriteAccess::Allowed
    );
    assert_eq!(
        journal::page(db, "firefly", None, 0).await.unwrap().len(),
        1
    );
    assert!(bench.cards.try_recv().is_err());
}

#[tokio::test]
async fn preview_refuses_invented_targets_ambient_authority_and_untrusted_output() {
    let bench = setup().await;
    let schema = bench.hub.registry.get(TOOL).unwrap().input_schema;
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["properties"]["code"]["maxLength"], 8192);
    assert_eq!(schema["properties"]["targets"]["maxItems"], 64);
    assert_eq!(schema["properties"]["references"]["maxItems"], 64);
    assert_eq!(schema["$defs"]["Row"]["properties"]["id"]["minimum"], 1);
    let valid = args("[]");
    let empty = plan(&bench, valid.clone()).await;
    assert_eq!(empty.value["matches"], json!([]), "{}", empty.to_text());

    for (key, value) in [
        ("code", json!("x".repeat(8193))),
        ("code", json!("x".repeat(65537))),
        ("code", json!("print('canary-held')")),
        ("code", json!("[[41,91,92]]")),
        ("code", json!("[[True,91]]")),
        ("code", json!("[[41,'91']]")),
        ("code", json!("[[41,91.0]]")),
        ("code", json!("'x' * 65536")),
        ("code", json!("raise Exception('canary-held')")),
        ("code", json!("{}")),
        ("code", json!("[[41,91], [41,92]]")),
        ("code", json!("[[41,91], [44,92]]")),
        ("code", json!("[[41,97]]")),
        ("code", json!("[[41,91], {'url': 'https://canary-held'}]")),
        ("code", json!("[[41,91]] * 65")),
        ("node_id", json!(NODE)),
        ("approved", json!(true)),
        ("apply", json!(true)),
        ("targets", json!(vec![&valid["targets"][0]; 65])),
        ("targets", json!([valid["targets"][0], valid["targets"][0]])),
        ("targets", json!([[1, 2, [], null]])),
        (
            "references",
            json!([{"id": 1, "version": 1, "facts": [], "previous_write": 1}]),
        ),
        ("targets", json!([{"id":1,"version":2,"facts":[HELD]}])),
        (
            "targets",
            json!([{"id":1,"version":2,"facts":[],"token":HELD}]),
        ),
        ("targets", json!([{"id":0,"version":2,"facts":[]}])),
        ("targets", json!([{"id":1,"version":0,"facts":[]}])),
        ("targets", json!([{"id":1,"version":2,"facts":vec![1;17]}])),
        (
            "targets",
            json!([{"id":1,"version":2,"facts": [9007199254740992_u64]}]),
        ),
        (
            "targets",
            json!([{"id":1,"version":2,"facts": [],"previous_write":99}]),
        ),
        ("target_operation", json!("https://canary-held")),
        ("target_operation", json!("services_lease")),
        (
            "target_operation",
            json!("services/firefly/books.example/PATCH/unknown/{id}"),
        ),
        (
            "target_operation",
            json!("services/firefly/books.example/PATCH/../danger/{id}"),
        ),
        (
            "target_operation",
            json!("services/firefly/books.example/DELETE/transactions/{id}"),
        ),
        (
            "target_operation",
            json!("services/paperless/archive.example/PATCH/documents/{id}"),
        ),
        ("reference_operation", json!(TARGET)),
    ] {
        let mut input = valid.clone();
        input[key] = value;
        let error = plan(&bench, input.clone()).await;
        assert!(error.is_error, "accepted: {input}");
        assert!(!error.to_text().contains(HELD), "{}", error.to_text());
    }
    assert!(
        journal::page(&bench.hub.db, "firefly", None, 0)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn preview_cannot_read_other_journal_entries_or_act_outside_the_turn() {
    let bench = setup().await;
    let db = &bench.hub.db;
    for (caller, visible) in [(Bench::outside(), false), (Caller::Thread(THREAD), true)] {
        let found = output(bench.call(caller, "search_tools", json!({"need":"python plan"}))).await;
        assert_eq!(
            found
                .value
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == TOOL),
            visible
        );
    }
    let pending = journal::start(
        db,
        Some(21),
        "firefly",
        "PATCH",
        "books.example",
        "/transactions/41",
    )
    .await
    .unwrap();
    let mut input = args("[]");
    input["targets"][0]["previous_write"] = json!(pending);
    assert!(plan(&bench, input).await.is_error);
    for (thread, service, method, host, path) in [
        (22, "firefly", "PATCH", "books.example", "/transactions/41"),
        (21, "other", "PATCH", "books.example", "/transactions/41"),
        (21, "firefly", "PUT", "books.example", "/transactions/41"),
        (21, "firefly", "PATCH", "other.example", "/transactions/41"),
        (21, "firefly", "PATCH", "books.example", "/transactions/42"),
    ] {
        let prior = journal::start(db, Some(thread), service, method, host, path)
            .await
            .unwrap();
        journal::finish(db, prior, 201, HELD.into(), HELD.into())
            .await
            .unwrap();
        let mut input = args("[]");
        input["targets"][0]["previous_write"] = json!(prior);
        assert!(plan(&bench, input).await.is_error);
    }
    let mut context = CallContext {
        caller: Caller::Thread(THREAD),
        topic: "conversation".into(),
        turn: None,
        cancelled: Default::default(),
    };
    assert!(
        bench
            .hub
            .registry
            .call_as(&context, TOOL, args("[]"))
            .await
            .is_error
    );
    context.turn = Some(1);
    context.cancelled.cancel();
    assert!(
        bench
            .hub
            .registry
            .call_as(&context, TOOL, args("[]"))
            .await
            .is_error
    );
    assert!(
        output(bench.call(Bench::outside(), TOOL, args("[]")))
            .await
            .is_error
    );
}

#[tokio::test]
async fn preview_discards_result_after_its_owner_turn_ends() {
    check_replaced_turn("[[41, 91]]").await;
}

#[tokio::test]
async fn preview_discards_errors_after_its_owner_turn_ends() {
    check_replaced_turn("raise ValueError('bad input')").await;
}

async fn check_replaced_turn(code: &str) {
    // The first check sees the owner turn. At the second check another turn has taken over.
    let checks = Arc::new(AtomicU64::new(0));
    let observed = checks.clone();
    let bench = setup_with_turn_check(Arc::new(move |thread, turn| {
        let active = observed.fetch_add(1, Ordering::Relaxed) + 1;
        Box::pin(async move { thread == THREAD && turn == active })
    }))
    .await;
    let result = plan(&bench, args(code)).await;
    assert_eq!(checks.load(Ordering::Relaxed), 2);
    assert!(result.is_error, "{}", result.to_text());
    assert!(result.to_text().contains("owner"), "{}", result.to_text());
    assert!(
        !result.to_text().contains("matches"),
        "{}",
        result.to_text()
    );

    let result = plan(&bench, args("[[42, 92]]")).await;
    assert_eq!(checks.load(Ordering::Relaxed), 3);
    assert!(result.is_error, "{}", result.to_text());
}

#[tokio::test]
async fn preview_discards_guest_stderr_without_changing_the_calculator() {
    let bench = setup().await;
    let log = bench._directory.path().join("test.log");
    let subscriber = tracing_subscriber::fmt()
        .with_writer(std::fs::File::create(&log).unwrap())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let calculator = output(bench.call(
        Caller::Thread(THREAD),
        "code_run_python",
        json!({"code": "import sys\nprint('normal-stderr', file=sys.stderr)\nassert TZ.key == 'Europe/Paris'\n1 + 1"}),
    ))
    .await;
    assert_eq!(calculator.value["value"], 2, "{}", calculator.to_text());
    let preview = plan(
        &bench,
        args("import sys\nprint('private-stderr', file=sys.stderr)\n[]"),
    )
    .await;
    assert_eq!(preview.value["matches"], json!([]), "{}", preview.to_text());
    let captured = std::fs::read_to_string(log).unwrap();
    assert!(captured.contains("normal-stderr"));
    assert!(!captured.contains("private-stderr"));
}
