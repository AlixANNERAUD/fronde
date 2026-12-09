use async_trait::async_trait;
use chrono::{TimeDelta, Utc};
use fronde_db::services::{self, AllowedOrigin, journal};
use fronde_hub::Hub;
use fronde_hub::config;
use fronde_hub::origin::Origin;
use fronde_hub::tools::{CallContext, ToolOutput};
use fronde_protocol::{Card, FieldValue, Outcome, RequestId, Response, SecretAnswer, SecretValue};
use fronde_requests::{Caller, Journal, Requests, ThreadId};
use reqwest::StatusCode;
use sea_orm::EntityTrait as _;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use wiremock::matchers::{body_string, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const HUB_TOKEN: &str = "test-hub-token-for-service-gateway";
const CREDENTIAL: &str = "test-service-token-7af9";
const COOKIE: &str = "test-session-cookie-80d2";
const WAIT: Duration = Duration::from_secs(30);

struct Cards(mpsc::UnboundedSender<(RequestId, Card, Caller)>);

#[async_trait]
impl Journal for Cards {
    async fn announce(
        &self,
        _: &str,
        id: RequestId,
        card: &Card,
        caller: &Caller,
    ) -> anyhow::Result<u64> {
        self.0.send((id, card.clone(), caller.clone())).unwrap();
        Ok(id)
    }

    async fn close(
        &self,
        _: &str,
        _: RequestId,
        _: &Outcome,
        _: Option<&str>,
    ) -> anyhow::Result<()> {
        Ok(())
    }
}

struct Bench {
    hub: Arc<Hub>,
    requests: Arc<Requests>,
    cards: mpsc::UnboundedReceiver<(RequestId, Card, Caller)>,
    address: SocketAddr,
    server: JoinHandle<()>,
    _directory: tempfile::TempDir,
}

impl Bench {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("fronde.toml");
        std::fs::write(
            &configuration,
            r#"
[server]
token = { env = "UNUSED" }
[data]
dir = "data"
timezone = "UTC"
user = "Test"
[memory]
git = false
[secrets]
backend = "file"
master_key = { file = "master.key" }
"#,
        )
        .unwrap();
        let configuration = config::load(&configuration).unwrap();
        fronde_hub::private::prepare_data_dir(&configuration.data.dir).unwrap();
        let database = fronde_db::open(&configuration.data.dir).await.unwrap();
        let (send, cards) = mpsc::unbounded_channel();
        let requests = Requests::open(database.clone(), Arc::new(Cards(send)))
            .await
            .unwrap();
        let hub = Arc::new(
            Hub::start(
                configuration,
                database,
                vec![],
                Some(requests.clone()),
                None,
                None,
            )
            .await
            .unwrap(),
        );
        let router = fronde::router(hub.clone(), HUB_TOKEN.into(), None);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            hub,
            requests,
            cards,
            address,
            server,
            _directory: directory,
        }
    }

    fn call(&self, caller: Caller, name: &'static str, arguments: Value) -> JoinHandle<ToolOutput> {
        let hub = self.hub.clone();
        let context = CallContext {
            caller,
            topic: "conversation".into(),
            turn: Some(1),
            cancelled: tokio_util::sync::CancellationToken::new(),
        };
        tokio::spawn(async move { hub.registry.call_as(&context, name, arguments).await })
    }

    async fn card(&mut self) -> (RequestId, Card, Caller) {
        tokio::time::timeout(WAIT, self.cards.recv())
            .await
            .unwrap()
            .unwrap()
    }

    fn url(&self, route: &str) -> String {
        format!("http://{}{route}", self.address)
    }

    async fn command(&self, arguments: &[&str]) -> Vec<u8> {
        let output = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
            .args(arguments)
            .env("FRONDE_URL", self.url(""))
            .env("FRONDE_HUB_TOKEN", HUB_TOKEN)
            .output()
            .await
            .unwrap();
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    fn outside() -> Caller {
        Caller::Mcp("test client".to_owned())
    }

    async fn add(&self, name: &str, origin: &str, policy: &str, via: &str) {
        let origin = Origin::parse(origin).unwrap();
        services::save(
            &self.hub.db,
            &self.hub.config.master_key_backends().unwrap(),
            AllowedOrigin {
                service: name.into(),
                origin: origin.to_string(),
                authority: origin.authority(),
                operations: None,
            },
            Some(policy),
            Some(via),
            None,
        )
        .await
        .unwrap();
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn output(call: JoinHandle<ToolOutput>) -> ToolOutput {
    tokio::time::timeout(WAIT, call).await.unwrap().unwrap()
}

fn secret(value: String) -> Response {
    Response::Form {
        values: BTreeMap::from([(
            "credential".to_owned(),
            FieldValue::Secret(SecretAnswer {
                secret: SecretValue::new(value),
            }),
        )]),
    }
}

#[tokio::test]
async fn service_setup_seals_copied_credentials_and_the_gateway_streams_writes() {
    let upstream = MockServer::start().await;
    let mut bench = Bench::new().await;
    let origin = Origin::parse(&upstream.uri()).unwrap();
    let host = origin.authority();
    let call = bench.call(
        Bench::outside(),
        "services_add",
        json!({
            "name": "inventory", "origin": upstream.uri(), "credential": "curl", "policy": "allow"
        }),
    );
    let (id, card, _) = bench.card().await;
    assert!(matches!(card, Card::Form { .. }));
    let copied = format!(
        "curl '{origin}/items' -H 'Authorization: Bearer {CREDENTIAL}' -b 'session={COOKIE}' \
         -H 'client-token: 1' -H 'app-platform: WebPlayer' \
         -H 'requestverificationtoken: csrf' -H 'Referer: {origin}/items' \
         -H 'Accept-Language: fr' -H 'User-Agent: browser' -H 'Sec-Fetch-Mode: cors' \
         -H 'Priority: u=1' -H 'Content-Type: text/plain' -H 'Cache-Control: no-cache' \
         -H 'Pragma: no-cache' -H 'DNT: 1' -H 'X-Forwarded-For: 192.0.2.1' \
         -H 'Connection: custom-hop' -H 'Custom-Hop: value' --compressed"
    );
    bench
        .requests
        .answer(id, secret(copied), "owner")
        .await
        .unwrap();
    let result = output(call).await;
    assert!(!result.is_error, "{}", result.to_text());
    assert!(!result.to_text().contains(CREDENTIAL));
    assert!(!result.to_text().contains(COOKIE));
    let row = fronde_entity::requests::Entity::find_by_id(id as i64)
        .one(&bench.hub.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.response, Some(json!({"type": "form", "values": {}})));
    let stored = services::origin(&bench.hub.db, "inventory", &host)
        .await
        .unwrap()
        .unwrap();
    assert!(
        services::credential(&bench.hub.db, None, &stored)
            .await
            .is_err()
    );

    let listing = output(bench.call(Bench::outside(), "services_list", json!({}))).await;
    assert_eq!(listing.value[0]["name"], "inventory");
    assert_eq!(listing.value[0]["origins"][0], origin.to_string());
    let search = output(bench.call(
        Bench::outside(),
        "search_tools",
        json!({"need": "check inventory"}),
    ))
    .await;
    assert_eq!(
        search.value.as_array().unwrap().last().unwrap()["service"],
        "inventory"
    );

    let description = search.value.as_array().unwrap().last().unwrap()["description"]
        .as_str()
        .unwrap();
    assert!(description.contains("Authorization: Bearer $FRONDE_HUB_TOKEN"));
    assert!(description.contains("$FRONDE_SERVICES/<service>/<host>/<path>"));

    let write = "x".repeat(journal::BODY_LIMIT + 50);
    let response_body = format!(
        "1 fruit; referer={origin}/items; token={CREDENTIAL}; cookie={COOKIE}\n{}",
        "y".repeat(journal::BODY_LIMIT + 50)
    );
    Mock::given(method("POST"))
        .and(path("/items"))
        .and(query_param("color", "blue"))
        .and(header(
            "authorization",
            format!("Bearer {CREDENTIAL}").as_str(),
        ))
        .and(header("cookie", format!("session={COOKIE}").as_str()))
        .and(header("client-token", "1"))
        .and(header("app-platform", "WebPlayer"))
        .and(header("requestverificationtoken", "csrf"))
        .and(header("referer", format!("{origin}/items").as_str()))
        .and(body_string(&write))
        .respond_with(
            ResponseTemplate::new(401)
                .insert_header("set-cookie", format!("session={COOKIE}").as_str())
                .insert_header("connection", "x-hop")
                .insert_header("x-hop", "response-hop")
                .insert_header("x-echo", CREDENTIAL)
                .set_body_string(response_body.clone()),
        )
        .expect(1)
        .mount(&upstream)
        .await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .post(bench.url(&format!("/s/inventory/{host}/items?color=blue")))
        .bearer_auth(HUB_TOKEN)
        .header("cookie", "caller=private")
        .header("connection", "x-hop")
        .header("x-hop", "request-hop")
        .body(write)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(response.headers().contains_key("fronde-service-hint"));
    for header in ["set-cookie", "x-hop"] {
        assert!(!response.headers().contains_key(header));
    }
    assert_eq!(response.headers()["x-echo"], CREDENTIAL);
    assert_eq!(response.text().await.unwrap(), response_body);
    let requests = upstream.received_requests().await.unwrap();
    for header in [
        "x-hop",
        "custom-hop",
        "accept-language",
        "user-agent",
        "sec-fetch-mode",
        "priority",
        "content-type",
        "cache-control",
        "pragma",
        "dnt",
        "x-forwarded-for",
    ] {
        assert!(!requests[0].headers.contains_key(header), "{header}");
    }

    let entries = tokio::time::timeout(WAIT, async {
        loop {
            let entries = journal::page(&bench.hub.db, "inventory", None, 0)
                .await
                .unwrap();
            if entries.first().is_some_and(|entry| entry.status.is_some()) {
                break entries;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(entries.len(), 1);
    let entry = &entries[0];
    assert_eq!(entry.thread, None);
    assert_eq!(entry.path, "/items?color=blue");
    assert_eq!(entry.status, Some(401));
    assert_eq!(entry.request_body.len(), journal::BODY_LIMIT);
    assert_eq!(entry.response_body.len(), journal::BODY_LIMIT);
    assert_eq!(&entry.response_body, &response_body[..journal::BODY_LIMIT]);
    let mut cli = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"));
    cli.env("FRONDE_URL", bench.url(""))
        .env("FRONDE_HUB_TOKEN", HUB_TOKEN);
    let list = cli.args(["services", "ls"]).output().await.unwrap();
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    assert!(
        String::from_utf8(list.stdout)
            .unwrap()
            .contains("services/inventory")
    );

    let export = tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde"))
        .args(["journal", "inventory"])
        .env("FRONDE_URL", bench.url(""))
        .env("FRONDE_HUB_TOKEN", HUB_TOKEN)
        .output()
        .await
        .unwrap();
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&export.stdout).unwrap(),
        serde_json::to_value(entry).unwrap()
    );
}

#[tokio::test]
async fn service_gateway_reports_uncertain_direct_writes() {
    let bench = Bench::new().await;
    let upstream = MockServer::start().await;
    Mock::given(method("POST"))
        .and(body_string("write"))
        .respond_with(ResponseTemplate::new(101))
        .expect(1)
        .mount(&upstream)
        .await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(101))
        .expect(1)
        .mount(&upstream)
        .await;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_origin = format!("http://{}", listener.local_addr().unwrap());
    // Close after the request body so the gateway cannot infer whether the write applied.
    let disconnect = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(socket);
        let mut line = Vec::new();
        loop {
            assert_ne!(reader.read_until(b'\n', &mut line).await.unwrap(), 0);
            if line == b"\r\n" {
                break;
            }
            line.clear();
        }
        let mut body = [0; 5];
        reader.read_exact(&mut body).await.unwrap();
        assert_eq!(&body, b"write");
    });

    let client = reqwest::Client::builder()
        .timeout(WAIT)
        .no_proxy()
        .build()
        .unwrap();
    let unknown = "The site may have applied this write. Check it before you send it again";
    for (name, origin, status) in [
        ("upgrade", upstream.uri(), StatusCode::SWITCHING_PROTOCOLS),
        ("disconnect", closed_origin, StatusCode::BAD_GATEWAY),
    ] {
        bench.add(name, &origin, "allow", "direct").await;
        let host = Origin::parse(&origin).unwrap().authority();
        let response = client
            .post(bench.url(&format!("/s/{name}/{host}/items")))
            .bearer_auth(HUB_TOKEN)
            .body("write")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(response.text().await.unwrap(), unknown);
        let entries = journal::page(&bench.hub.db, name, None, 0).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].status, Some(i64::from(status.as_u16())));
        assert_eq!(entries[0].response_body, unknown);
    }
    tokio::time::timeout(WAIT, disconnect)
        .await
        .unwrap()
        .unwrap();

    let response = client
        .get(bench.url(&format!("/s/upgrade/{}/items", upstream.address())))
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        response.text().await.unwrap(),
        "The gateway could not reach the service. Check its origin and try again."
    );
    upstream.verify().await;
}

#[tokio::test]
async fn service_gateway_refuses_unlisted_origins_metadata_and_writes_without_permission() {
    let upstream = MockServer::start().await;
    let mut bench = Bench::new().await;
    let host = Origin::parse(&upstream.uri()).unwrap().authority();
    for (name, policy, via) in [
        ("catalogue", "read_only", "direct"),
        ("sales", "lease", "direct"),
        ("bank", "read_only", "browser"),
    ] {
        bench.add(name, &upstream.uri(), policy, via).await;
    }
    bench
        .add("local", "http://169.254.169.254", "read_only", "direct")
        .await;
    Mock::given(method("GET"))
        .and(path("/list"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&upstream)
        .await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let response = client
        .get(bench.url(&format!("/s/{HUB_TOKEN}/catalogue/{host}/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let requested = upstream.received_requests().await.unwrap();
    assert!(!requested[0].headers.contains_key("authorization"));
    let response = client
        .get(bench.url(&format!("/s/catalogue/{host}/list")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    for (service, host, status, hint) in [
        ("catalogue", &host[..], StatusCode::FORBIDDEN, "read method"),
        ("sales", &host[..], StatusCode::FORBIDDEN, "fronde lease"),
        ("bank", &host[..], StatusCode::FORBIDDEN, "read method"),
        (
            "catalogue",
            "example.org",
            StatusCode::FORBIDDEN,
            "host listed",
        ),
    ] {
        let response = client
            .post(bench.url(&format!("/s/{service}/{host}/list")))
            .bearer_auth(HUB_TOKEN)
            .body("request refused before forwarding")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        let body = response.text().await.unwrap();
        assert!(body.contains(hint), "{body}");
        assert!(!body.contains(HUB_TOKEN));
    }
    let bank_url = bench.url(&format!("/s/bank/{host}/list"));
    let response = client
        .get(&bank_url)
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.text().await.unwrap(),
        "Pair a browser device at /auth/browser, then try again."
    );
    assert!(matches!(
        bench.cards.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));

    fronde_db::browser_devices::add(
        &bench.hub.db,
        fronde_db::browser_devices::Device {
            id: "test-browser".into(),
            name: "Test browser".into(),
            browser: "Chromium".into(),
            extension_version: "2.0.0".into(),
            token_hash: vec![0; 32],
        },
    )
    .await
    .unwrap();
    let response = client
        .get(&bank_url)
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response.text().await.unwrap().contains("paired browser"));
    let (_, card, _) = bench.card().await;
    assert!(matches!(card, Card::Form { message, .. }
        if message.starts_with("Ouvre ton navigateur pour que Fronde accède à bank")));

    let response = client
        .get(bench.url("/s/local/169.254.169.254/"))
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    bench
        .add("plain", "http://192.0.2.1", "read_only", "direct")
        .await;
    let response = client
        .get(bench.url("/s/plain/192.0.2.1/"))
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    let response = client
        .request(
            reqwest::Method::OPTIONS,
            bench.url(&format!("/s/catalogue/{host}/list")),
        )
        .bearer_auth(HUB_TOKEN)
        .body("request refused before forwarding")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let entries = journal::page(&bench.hub.db, "catalogue", None, 0)
        .await
        .unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|entry| entry.status == Some(403)));
    assert!(
        entries
            .iter()
            .all(|entry| entry.request_body == "request refused before forwarding")
    );
}

#[tokio::test]
async fn service_lease_card_grants_only_its_thread_and_concurrent_writes_spend_once() {
    use journal::WriteAccess::{Allowed, LeaseExpired, LeaseRequired, LeaseSpent};
    let mut bench = Bench::new().await;
    bench
        .add("shop", "https://shop.example.org", "lease", "direct")
        .await;
    let thread = ThreadId(21);
    let lease = bench.call(
        Caller::Thread(thread),
        "services_lease",
        json!({
            "service": "shop", "plan": "# Plan\nReplace one title.", "max": 1
        }),
    );
    let (id, card, caller) = bench.card().await;
    assert_eq!(caller, Caller::Thread(thread));
    let Card::Permission { title, body, .. } = card else {
        panic!("expected permission")
    };
    assert!(title.contains("1") && title.contains("shop"));
    assert_eq!(body.as_deref(), Some("# Plan\nReplace one title."));
    assert_eq!(
        journal::authorize_write(&bench.hub.db, "shop", Some(thread.0), Utc::now())
            .await
            .unwrap(),
        LeaseRequired
    );
    bench
        .requests
        .answer(
            id,
            Response::Permission {
                choice: "allow".into(),
            },
            "owner",
        )
        .await
        .unwrap();
    let lease = output(lease).await;
    assert!(!lease.is_error, "{}", lease.to_text());
    let expires = lease.value["expires_at"]
        .as_str()
        .unwrap()
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    let now = Utc::now();
    for other in [None, Some(thread.0 + 1)] {
        assert_eq!(
            journal::authorize_write(&bench.hub.db, "shop", other, now)
                .await
                .unwrap(),
            LeaseRequired
        );
    }
    assert_eq!(
        journal::authorize_write(&bench.hub.db, "shop", Some(thread.0), expires)
            .await
            .unwrap(),
        LeaseExpired
    );
    let spend = || journal::authorize_write(&bench.hub.db, "shop", Some(thread.0), now);
    let (first, second) = tokio::join!(spend(), spend());
    assert!(matches!(
        (first.unwrap(), second.unwrap()),
        (Allowed, LeaseSpent) | (LeaseSpent, Allowed)
    ));
    assert!(expires - now > TimeDelta::minutes(29));
}

#[tokio::test]
async fn service_setup_refuses_cross_origin_curl_and_accepts_a_named_token() {
    let upstream = MockServer::start().await;
    let mut bench = Bench::new().await;
    let call = bench.call(
        Bench::outside(),
        "services_add",
        json!({
            "name": "catalogue", "origin": upstream.uri(), "credential": "curl"
        }),
    );
    let (id, _, _) = bench.card().await;
    bench
        .requests
        .answer(
            id,
            secret(format!(
                "curl 'https://other.example/secret' -H 'Authorization: Bearer {CREDENTIAL}'"
            )),
            "owner",
        )
        .await
        .unwrap();
    let result = output(call).await;
    assert!(result.is_error);
    assert!(result.to_text().contains("origin shown"));
    assert!(!result.to_text().contains(CREDENTIAL));
    assert!(
        services::find(&bench.hub.db, "catalogue")
            .await
            .unwrap()
            .is_none()
    );

    let call = bench.call(
        Bench::outside(),
        "services_add",
        json!({
            "name": "catalogue", "origin": upstream.uri(), "header": "X-API-Key", "bank": true
        }),
    );
    let (id, _, _) = bench.card().await;
    bench
        .requests
        .answer(id, secret(CREDENTIAL.to_owned()), "owner")
        .await
        .unwrap();
    assert!(!output(call).await.is_error);
    let service = services::find(&bench.hub.db, "catalogue")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(service.policy, "read_only");
    assert_eq!(service.via, "direct");
    Mock::given(method("GET"))
        .and(header("x-api-key", CREDENTIAL))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&upstream)
        .await;
    let host = Origin::parse(&upstream.uri()).unwrap().authority();
    let response = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .get(bench.url(&format!("/s/{HUB_TOKEN}/catalogue/{host}/")))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let requested = upstream.received_requests().await.unwrap();
    assert!(!requested[0].headers.contains_key("authorization"));
}

#[tokio::test]
async fn service_schema_operations_are_searchable_and_describable_from_the_cli() {
    let bench = Bench::new().await;
    bench
        .add("inventory", "https://api.example.org", "lease", "direct")
        .await;
    bench
        .add("inventory", "https://graph.example.org", "lease", "direct")
        .await;
    let rest = json!({
        "openapi": "3.1.0",
        "paths": {
            "/items/{id}": {
                "parameters": [{"name": "id", "in": "path", "required": true}],
                "get": {"operationId": "getItem", "summary": "Read an inventory item"}
            }
        }
    });
    let graph = json!({
        "data": {"__schema": {
            "queryType": {"name": "Query"},
            "mutationType": {"name": "Mutation"},
            "types": [
                {"name": "Query", "fields": [{"name": "shipment", "description": "Read a shipment"}]},
                {"name": "Mutation", "fields": [
                    {"name": "cancelShipment", "description": "Cancel a shipment", "args": [{"name": "id"}]}
                ]}
            ]
        }}
    });
    let schema = bench._directory.path().join("schema.json");
    for (authority, document, path) in [
        ("api.example.org", rest, "/api"),
        ("graph.example.org", graph, "/graph"),
    ] {
        std::fs::write(&schema, serde_json::to_vec(&document).unwrap()).unwrap();
        let reply = bench
            .command(&[
                "services",
                "schema",
                "inventory",
                authority,
                schema.to_str().unwrap(),
                "--path",
                path,
            ])
            .await;
        assert_eq!(
            serde_json::from_slice::<Value>(&reply).unwrap()["authority"],
            authority
        );
    }

    let results = bench.command(&["search", "item shipment", "--json"]).await;
    let results: Vec<Value> = serde_json::from_slice(&results).unwrap();
    let rest = "services/inventory/api.example.org/GET/api/items/{id}";
    let query = "services/inventory/graph.example.org/query/shipment";
    let mutation = "services/inventory/graph.example.org/mutation/cancelShipment";
    for name in [rest, query, mutation] {
        assert!(
            results.iter().any(|result| result["operation"] == name),
            "{results:?}"
        );
    }
    let short = bench.command(&["search", "it", "--json"]).await;
    let short: Vec<Value> = serde_json::from_slice(&short).unwrap();
    assert!(short.iter().all(|result| result.get("operation").is_none()));

    let rest = bench.command(&["describe", rest, "--json"]).await;
    let rest: Value = serde_json::from_slice(&rest).unwrap();
    assert_eq!(
        rest["gateway_path"],
        "/inventory/api.example.org/api/items/{id}"
    );
    assert_eq!(rest["details"]["path_parameters"][0]["name"], "id");
    let mutation = bench.command(&["describe", mutation, "--json"]).await;
    let mutation: Value = serde_json::from_slice(&mutation).unwrap();
    assert_eq!(mutation["method"], "POST");
    assert_eq!(mutation["details"]["arguments"][0]["name"], "id");
    assert_eq!(
        mutation["gateway_path"],
        "/inventory/graph.example.org/graph"
    );
}

#[tokio::test]
async fn service_gateway_rewrites_same_origin_redirects_and_relays_encoded_responses() {
    // The gzip encoding of "1 fruit".
    const ENCODED: &[u8] = &[
        31, 139, 8, 0, 0, 0, 0, 0, 2, 255, 51, 84, 72, 43, 42, 205, 44, 1, 0, 36, 81, 253, 242, 7,
        0, 0, 0,
    ];

    let upstream = MockServer::start().await;
    let bench = Bench::new().await;
    let origin = Origin::parse(&upstream.uri()).unwrap();
    let host = origin.authority();
    services::save(
        &bench.hub.db,
        &bench.hub.config.master_key_backends().unwrap(),
        AllowedOrigin {
            service: "inventory".into(),
            origin: origin.to_string(),
            authority: host.clone(),
            operations: None,
        },
        Some("read_only"),
        None,
        Some(&r#"{"client-token":"1"}"#.into()),
    )
    .await
    .unwrap();

    let absolute = format!("{origin}/items/?page=1#top");
    for (path_name, location) in [
        ("/items", "items/?page=1#top"),
        ("/absolute", &absolute),
        ("/other", "https://example.org/items/"),
    ] {
        Mock::given(method("GET"))
            .and(path(path_name))
            .respond_with(ResponseTemplate::new(301).insert_header("location", location))
            .mount(&upstream)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/items/"))
        .and(query_param("page", "1"))
        .and(header("client-token", "1"))
        .and(header("accept-encoding", "gzip"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-encoding", "gzip")
                .set_body_bytes(ENCODED),
        )
        .expect(1)
        .mount(&upstream)
        .await;

    let client = reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let bearer_route = format!("/s/inventory/{host}");
    let token_route = format!("/s/{HUB_TOKEN}/inventory/{host}");
    for (route, path) in [(&bearer_route, "/items"), (&token_route, "/absolute")] {
        let request = client.get(bench.url(&format!("{route}{path}")));
        let request = if route == &bearer_route {
            request.bearer_auth(HUB_TOKEN)
        } else {
            request
        };
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
        assert_eq!(
            response.headers()["location"].to_str().unwrap(),
            format!("{route}/items/?page=1#top")
        );
    }

    let response = client
        .get(bench.url(&format!("{bearer_route}/other")))
        .bearer_auth(HUB_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
    assert!(!response.headers().contains_key("location"));

    let response = client
        .get(bench.url(&format!("{bearer_route}/items/?page=1")))
        .bearer_auth(HUB_TOKEN)
        .header("accept-encoding", "gzip")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-encoding"], "gzip");
    assert_eq!(response.bytes().await.unwrap().as_ref(), ENCODED);
}

#[tokio::test]
async fn services_remove_recovers_from_a_missing_key_and_preserves_the_journal() {
    let mut bench = Bench::new().await;
    bench
        .add("other", "https://example.org", "lease", "direct")
        .await;
    let removal = bench.call(
        Bench::outside(),
        "services_remove",
        json!({"name": "other"}),
    );
    let (id, card, _) = bench.card().await;
    assert!(matches!(card, Card::Form { submit: Some(label), .. } if label == "Supprimer"));
    bench
        .requests
        .answer(
            id,
            Response::Form {
                values: BTreeMap::new(),
            },
            "owner",
        )
        .await
        .unwrap();
    let result = output(removal).await;
    assert!(!result.is_error, "{}", result.to_text());
    assert!(
        services::find(&bench.hub.db, "other")
            .await
            .unwrap()
            .is_none()
    );

    let backends = bench.hub.config.master_key_backends().unwrap();
    for host in ["api.example.org", "files.example.org"] {
        services::save(
            &bench.hub.db,
            &backends,
            AllowedOrigin {
                service: "inventory".into(),
                origin: format!("https://{host}"),
                authority: host.into(),
                operations: None,
            },
            None,
            None,
            Some(&r#"{"client-token":"1"}"#.into()),
        )
        .await
        .unwrap();
    }
    journal::open_lease(&bench.hub.db, "inventory", 21, 2, Utc::now())
        .await
        .unwrap();
    journal::start(
        &bench.hub.db,
        Some(21),
        "inventory",
        "POST",
        "api.example.org",
        "/items",
    )
    .await
    .unwrap();

    std::fs::remove_file(bench._directory.path().join("master.key")).unwrap();
    assert!(backends.load(&bench.hub.db).await.is_err());
    let configuration = bench._directory.path().join("fronde.toml");
    // The test server does not hold a data directory lock. Stop it before using the offline command.
    bench.server.abort();
    bench
        .command(&[
            "services",
            "remove",
            "inventory",
            "--config",
            configuration.to_str().unwrap(),
        ])
        .await;
    assert!(
        services::find(&bench.hub.db, "inventory")
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        fronde_entity::service_origins::Entity::find()
            .all(&bench.hub.db)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        fronde_entity::service_leases::Entity::find()
            .all(&bench.hub.db)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        fronde_entity::secrets::Entity::find()
            .all(&bench.hub.db)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        journal::page(&bench.hub.db, "inventory", None, 0)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(backends.load(&bench.hub.db).await.unwrap().is_none());
}
