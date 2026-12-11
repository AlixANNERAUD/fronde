use super::*;
use fronde_db::secret_store::Placed;
use fronde_hub::tools::CallContext;
use fronde_protocol::{
    Card, ChoiceAnswer, Field, FieldValue, Outcome, RequestId, Response as CardResponse, ThreadId,
};
use fronde_requests::{Ask, Caller, Journal, Requests};
use futures::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::test]
async fn browser_protocol_pairs_once_routes_results_and_revokes() {
    let directory = tempfile::tempdir().unwrap();
    let database = fronde_db::open(directory.path()).await.unwrap();
    let browser = Arc::new(Browser::new(database));
    assert!(matches!(
        browser.connection(None).await,
        Err(Failure::NoPairedDevice)
    ));
    let code = browser.pairing_code().await.unwrap();
    assert!(code.split('-').all(
        |part| part.len() == 4 && part.bytes().all(|byte| b"ACDEFGHJKMNPQRTW".contains(&byte))
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("ws://{}/ws/browser", listener.local_addr().unwrap());
    let router = browser.clone().router();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    for origin in [
        "https://example.com",
        "null",
        "file://",
        "chrome-extension://",
    ] {
        let mut page = address.as_str().into_client_request().unwrap();
        page.headers_mut().insert("origin", origin.parse().unwrap());
        let refused = connect_async(page).await.unwrap_err();
        assert!(
            matches!(refused, tokio_tungstenite::tungstenite::Error::Http(response)
            if response.status() == StatusCode::FORBIDDEN)
        );
    }
    for origin in [
        "chrome-extension://extensionid",
        "moz-extension://browser-id",
    ] {
        let mut extension = address.as_str().into_client_request().unwrap();
        extension
            .headers_mut()
            .insert("origin", origin.parse().unwrap());
        let (mut socket, _) = connect_async(extension).await.unwrap();
        socket.close(None).await.unwrap();
    }

    let (mut socket, _) = connect_async(&address).await.unwrap();
    write_frame(&mut socket, json!({"type": "future_message"})).await;
    let pair = json!({
        "type": "pair", "protocol": 3, "code": code,
        "device": {"name": "Fake browser", "browser": "firefox", "extension_version": "0.1.0"}
    });
    write_frame(&mut socket, pair.clone()).await;
    let paired = read_frame(&mut socket).await;
    assert_eq!(paired["type"], "paired");
    let id = paired["device_id"].as_str().unwrap();
    let token = paired["device_token"].as_str().unwrap();

    let (mut duplicate, _) = connect_async(&address).await.unwrap();
    write_frame(&mut duplicate, pair.clone()).await;
    let refusal = read_frame(&mut duplicate).await;
    assert_eq!(refusal["reason"], "bad_code");

    let connection = browser.connection(Some(id)).await.unwrap();
    let request = tokio::spawn(async move {
        connection
            .call(
                json!({"type": "page", "action": "open", "url": "https://example.com/"}),
                Duration::from_secs(2),
            )
            .await
    });
    let wire = read_frame(&mut socket).await;
    assert_eq!(wire["action"], "open");
    let result = json!({"type": "result", "id": wire["id"], "ok": true, "value": {"tab": 42}});
    write_frame(&mut socket, result).await;
    assert_eq!(request.await.unwrap().unwrap()["tab"], 42);

    let connection = browser.connection(Some(id)).await.unwrap();
    let pending = tokio::spawn(async move {
        connection
            .call(
                json!({"type": "page", "action": "screenshot", "tab": 42}),
                Duration::from_secs(5),
            )
            .await
    });
    let screenshot = read_frame(&mut socket).await;
    assert_eq!(screenshot["action"], "screenshot");
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    assert_eq!(
        read_frame(&mut socket).await,
        json!({"type": "cancel", "id": screenshot["id"]})
    );

    let connection = browser.connection(Some(id)).await.unwrap();
    let request = tokio::spawn(async move {
        connection
            .call(
                json!({"type": "fetch", "service": "shop", "method": "GET", "url": "https://shop.example/"}),
                Duration::from_secs(2),
            )
            .await
    });
    let fetch = read_frame(&mut socket).await;
    write_frame(
        &mut socket,
        json!({"type": "result", "id": fetch["id"], "ok": false, "error": {
            "code": "origin_not_permitted",
            "origin": "https://account.example",
            "message": "Approve the account site."
        }}),
    )
    .await;
    let Err(Failure::OriginNotPermitted(Some(origin))) = request.await.unwrap() else {
        panic!("Expected the origin from the browser's refusal.");
    };
    assert_eq!(origin.to_string(), "https://account.example");

    let mut second_pair = pair.clone();
    second_pair["code"] = json!(browser.pairing_code().await.unwrap());
    second_pair["device"]["name"] = json!("Second browser");
    let (mut second, _) = connect_async(&address).await.unwrap();
    write_frame(&mut second, second_pair).await;
    let second_paired = read_frame(&mut second).await;
    let second_id = second_paired["device_id"].as_str().unwrap();
    let Err(error @ Failure::Ambiguous(_)) = browser.connection(None).await else {
        panic!("Expected an explicit device selection.");
    };
    let hint = error.hint();
    for value in [
        id,
        second_id,
        "Fake browser",
        "Second browser",
        "Fronde-Browser-Device",
        "--device",
        "device",
    ] {
        assert!(hint.contains(value));
    }
    browser.revoke(second_id).await.unwrap();

    let connection = browser.connection(Some(id)).await.unwrap();
    let request = tokio::spawn(async move {
        connection
            .call(
                json!({"type": "page", "action": "snapshot", "tab": 42}),
                Duration::from_secs(2),
            )
            .await
    });
    let wire = read_frame(&mut socket).await;
    let detail = format!("Site\u{202e} {} Check the page.", "x".repeat(600));
    write_frame(
        &mut socket,
        json!({"type": "result", "id": wire["id"], "ok": false,
        "error": {"code": "timeout", "message": detail}}),
    )
    .await;
    let hint = request.await.unwrap().unwrap_err().hint();
    assert!(hint.starts_with("Site�"));
    assert!(hint.ends_with("Check the page."));
    assert!(hint.chars().count() <= 512);

    let hello = json!({"type": "hello", "protocol": 3, "device_id": id, "device_token": token, "device": pair["device"]});
    let (mut reconnect, _) = connect_async(&address).await.unwrap();
    write_frame(&mut reconnect, hello.clone()).await;
    assert_eq!(read_frame(&mut reconnect).await["type"], "welcome");
    write_frame(&mut reconnect, json!({"type": "ping"})).await;
    assert_eq!(read_frame(&mut reconnect).await, json!({"type": "pong"}));
    browser.revoke(id).await.unwrap();
    assert_eq!(read_frame(&mut reconnect).await["type"], "revoked");
    let (mut revoked, _) = connect_async(&address).await.unwrap();
    write_frame(&mut revoked, hello).await;
    assert_eq!(read_frame(&mut revoked).await["reason"], "unknown_device");
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}

#[test]
fn browser_cookie_scope_matches_parent_domains_and_full_path_segments() {
    use super::cookies::cookie_header_for_test;
    let payload = json!([
        {"name": "parent", "value": "yes", "domain": ".example.com", "path": "/api", "secure": true, "host_only": false, "expires": 4_000_000_000.0},
        {"name": "host", "value": "no", "domain": "example.com", "path": "/", "secure": true, "host_only": true, "expires": 4_000_000_000.0},
        {"name": "expired", "value": "no", "domain": "api.example.com", "path": "/", "secure": true, "host_only": true, "expires": 1.0}
    ]);
    assert_eq!(
        cookie_header_for_test(&payload, "https://api.example.com/api/items").unwrap(),
        "parent=yes",
    );
    assert!(cookie_header_for_test(&payload, "https://api.example.com/apix").is_none());
    assert!(cookie_header_for_test(&payload, "https://notexample.com/api/items").is_none());
}

#[tokio::test]
async fn browser_service_connects_imports_cookies_and_journals_writes() {
    use base64::engine::general_purpose::STANDARD;
    use fronde_db::services::{self, AllowedOrigin, journal};

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("fronde.toml");
    std::fs::write(
        &file,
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
    let configuration = fronde_hub::config::load(&file).unwrap();
    fronde_hub::private::prepare_data_dir(&configuration.data.dir).unwrap();
    let database = fronde_db::open(&configuration.data.dir).await.unwrap();
    let origin = "https://shop.example";
    let (send, mut cards) = mpsc::unbounded_channel();
    let requests = Requests::open(database.clone(), Arc::new(TestJournal(send)))
        .await
        .unwrap();
    let hub = Arc::new(
        fronde_hub::Hub::start(
            configuration,
            database.clone(),
            vec![],
            Some(requests.clone()),
            None,
            None,
        )
        .await
        .unwrap(),
    );
    let store = hub.secrets.clone().unwrap();
    let browser = Arc::new(Browser::new(database.clone()));
    let code = browser.pairing_code().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let token = "test-gateway-token";
    let app = crate::router_with_browser(hub.clone(), token.into(), None, browser.clone())
        .merge(browser.router());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let (mut socket, _) = connect_async(format!("ws://{address}/ws/browser"))
        .await
        .unwrap();
    write_frame(
        &mut socket,
        json!({
            "type": "pair", "protocol": 3, "code": code,
            "device": {"name": "Fake browser", "browser": "chrome", "extension_version": "0.1.0"}
        }),
    )
    .await;
    assert_eq!(read_frame(&mut socket).await["type"], "paired");

    let call = |tool, arguments| {
        let hub = hub.clone();
        let context = CallContext {
            caller: Caller::Mcp("test client".into()),
            topic: fronde_hub::mcp::TOPIC.into(),
            turn: None,
            cancelled: tokio_util::sync::CancellationToken::new(),
        };
        tokio::spawn(async move { hub.registry.call_as(&context, tool, arguments).await })
    };
    services::save(
        &store,
        AllowedOrigin {
            service: "shop".into(),
            authority: "shop.example".into(),
            origin: origin.into(),
            operations: None,
        },
        None,
        None,
        None,
    )
    .await
    .unwrap();
    let conflict = call(
        "services_connect",
        json!({
            "service": "shop", "start": "http://shop.example/login",
        }),
    )
    .await
    .unwrap();
    assert!(conflict.is_error);
    assert!(
        conflict
            .value
            .as_str()
            .unwrap()
            .contains("different service name")
    );

    let connect = call(
        "services_connect",
        json!({
            "service": "shop", "start": format!("{origin}/sign-in")
        }),
    );
    let (card, message) = timeout(Duration::from_secs(5), cards.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(message, Card::Form { message, .. } if message.starts_with("Connecter shop")
        && message.contains("actuellement une connexion directe"))
    );
    let sign_in = read_frame(&mut socket).await;
    assert_eq!(sign_in["type"], "sign_in");
    assert_eq!(sign_in["url"], "https://shop.example/sign-in");
    requests
        .answer(
            card,
            CardResponse::Form {
                values: Default::default(),
            },
            "owner",
        )
        .await
        .unwrap();
    assert_eq!(
        read_frame(&mut socket).await,
        json!({"type": "confirm_sign_in", "id": sign_in["id"]})
    );
    write_frame(
        &mut socket,
        json!({"type": "result", "id": sign_in["id"], "ok": true, "value": {"tab": 42, "url": origin}}),
    )
    .await;
    assert!(!connect.await.unwrap().is_error);
    let service = services::find(&database, "shop").await.unwrap().unwrap();
    assert_eq!(service.via, "browser");
    assert_eq!(service.policy, "lease");
    let allowed = services::origin(&database, "shop", "shop.example")
        .await
        .unwrap()
        .unwrap();

    let declined = call(
        "services_connect",
        json!({"service": "other", "start": origin}),
    );
    let (card, _) = timeout(Duration::from_secs(5), cards.recv())
        .await
        .unwrap()
        .unwrap();
    let sign_in = read_frame(&mut socket).await;
    requests
        .answer(card, CardResponse::Decline, "owner")
        .await
        .unwrap();
    assert_eq!(
        read_frame(&mut socket).await,
        json!({"type": "cancel", "id": sign_in["id"]})
    );
    let declined = declined.await.unwrap();
    assert!(declined.is_error);
    assert!(declined.value.as_str().unwrap().contains("user declined"));
    assert!(services::find(&database, "other").await.unwrap().is_none());

    let insecure = "http://insecure.example";
    services::save(
        &store,
        AllowedOrigin {
            service: "shop".into(),
            authority: "insecure.example".into(),
            origin: insecure.into(),
            operations: None,
        },
        None,
        None,
        None,
    )
    .await
    .unwrap();
    let export = call("services_export_cookies", json!({"service":"shop"}));
    // The owner first chooses how long the node keeps the cookies.
    let (card, shown) = timeout(Duration::from_secs(5), cards.recv())
        .await
        .unwrap()
        .unwrap();
    let Card::Form { fields, .. } = shown else {
        panic!("{shown:?}");
    };
    assert!(matches!(
        &fields[..],
        [Field::Choice { default: Some(default), options, .. }]
            if default == "30 jours" && options.len() == 3
    ));
    requests
        .answer(card, lifetime("30 jours"), "owner")
        .await
        .unwrap();
    let export_cookies = read_frame(&mut socket).await;
    assert_eq!(export_cookies["type"], "export_cookies");
    assert_eq!(export_cookies["origins"], json!([origin]));
    write_frame(
        &mut socket,
        json!({
            "type":"result", "id":export_cookies["id"], "ok":true, "value": {
                "cookies": [{"name":"session", "value":"test-cookie", "domain":"shop.example",
                             "path":"/orders", "secure":true, "host_only":true,
                             "http_only":true, "same_site":"lax"},
                            {"name":"dropped", "value":"invalid value", "domain":"shop.example",
                             "path":"/", "secure":true, "host_only":true}]
            },
        }),
    )
    .await;
    let export = export.await.unwrap();
    assert!(!export.is_error);
    assert!(export.value["expires_at"].is_string(), "{:?}", export.value);
    let mut summary = export.value.clone();
    summary.as_object_mut().unwrap().remove("expires_at");
    assert_eq!(
        summary,
        json!({"service":"shop", "cookies":1, "dropped":1, "skipped_origins":[insecure]})
    );
    let address_url = reqwest::Url::parse("https://shop.example/orders").unwrap();
    let Placed::Kept(cookie) = imported_header(&database, Some(&store), &allowed, &address_url)
        .await
        .unwrap()
    else {
        panic!("the cookies are not kept");
    };
    assert_eq!(cookie, "session=test-cookie");

    let denied = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
        .post(format!("http://{address}/s/shop/shop.example/orders"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert!(denied.text().await.unwrap().contains("fronde lease"));

    services::save(&store, allowed.clone(), Some("allow"), None, None)
        .await
        .unwrap();
    let write = tokio::spawn(async move {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .post(format!(
                "http://{address}/s/shop/shop.example/orders?page=2"
            ))
            .bearer_auth(token)
            .body("update order")
            .send()
            .await
            .unwrap()
    });
    let permission = read_frame(&mut socket).await;
    assert_eq!(permission["type"], "permission");
    assert_eq!(permission["origin"], origin);
    write_frame(
        &mut socket,
        json!({
            "type": "result", "id": permission["id"], "ok": true, "value": {"granted": true}
        }),
    )
    .await;
    let fetch = read_frame(&mut socket).await;
    assert_eq!(fetch["type"], "fetch");
    assert_eq!(fetch["service"], "shop");
    assert_eq!(fetch["method"], "POST");
    assert_eq!(fetch["url"], "https://shop.example/orders?page=2");
    assert_eq!(fetch["body"], STANDARD.encode("update order"));
    assert!(
        !fetch["headers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|header| header[0] == "authorization")
    );
    write_frame(
        &mut socket,
        json!({
            "type": "result", "id": fetch["id"], "ok": true, "value": {
                "status": 201, "url": fetch["url"],
                "headers": [
                    ["content-type", "text/plain"],
                    ["set-cookie", "hidden=true"],
                    ["location", "orders/42?detail=yes#summary"]
                ],
                "body": STANDARD.encode("order updated"), "truncated": false,
            },
        }),
    )
    .await;
    let response = write.await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert!(!response.headers().contains_key(header::SET_COOKIE));
    assert_eq!(
        response.headers()[header::LOCATION],
        "/s/shop/shop.example/orders/42?detail=yes#summary"
    );
    assert_eq!(response.text().await.unwrap(), "order updated");
    let entries = journal::page(&database, "shop", None, 0).await.unwrap();
    assert_eq!(entries.len(), 2);
    let entry = entries
        .iter()
        .find(|entry| entry.path == "/orders?page=2")
        .unwrap();
    assert_eq!(entry.status, Some(201));
    assert_eq!(entry.request_body, "update order");
    assert_eq!(entry.response_body, "order updated");

    let redirect = "https://account.example";
    services::save(
        &store,
        AllowedOrigin {
            service: "shop".into(),
            authority: "account.example".into(),
            origin: redirect.into(),
            operations: None,
        },
        None,
        None,
        None,
    )
    .await
    .unwrap();
    let read = tokio::spawn(async move {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .get(format!("http://{address}/s/shop/shop.example/orders"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
    });
    for expected in [origin, redirect] {
        let permission = read_frame(&mut socket).await;
        assert_eq!(permission["type"], "permission");
        assert_eq!(permission["origin"], expected);
        write_frame(
            &mut socket,
            json!({"type": "result", "id": permission["id"], "ok": true, "value": {"granted": true}}),
        ).await;
        let fetch = read_frame(&mut socket).await;
        assert_eq!(fetch["method"], "GET");
        write_frame(
            &mut socket,
            json!({"type": "result", "id": fetch["id"], "ok": false, "error": {
                "code": "origin_not_permitted", "origin": redirect,
            }}),
        )
        .await;
    }
    let response = read.await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let hint = response.text().await.unwrap();
    assert!(hint.contains(redirect) && hint.contains("browser_navigate"));

    let send_write = || {
        tokio::spawn(async move {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap()
                .post(format!("http://{address}/s/shop/shop.example/orders"))
                .bearer_auth(token)
                .body("update order")
                .send()
                .await
                .unwrap()
        })
    };
    let unknown = "The site may have applied this write. Check it before you send it again";
    let timeout_hint = "Check that the page loaded.";
    for (tool, arguments, expected) in [
        (
            "browser_click",
            json!({"tab": 42, "selector": "button"}),
            unknown,
        ),
        (
            "browser_type",
            json!({"tab": 42, "selector": "input", "text": "test", "submit": true}),
            unknown,
        ),
        (
            "browser_type",
            json!({"tab": 42, "selector": "input", "text": "test"}),
            timeout_hint,
        ),
    ] {
        let action = call(tool, arguments);
        let frame = read_frame(&mut socket).await;
        assert_eq!(frame["type"], "page");
        write_frame(
            &mut socket,
            json!({"type": "result", "id": frame["id"], "ok": false, "error": {
                "code": "timeout", "message": timeout_hint,
            }}),
        )
        .await;
        let output = action.await.unwrap();
        assert!(output.is_error);
        assert_eq!(output.value, expected);
    }
    for (problem, expected) in [
        ("permission", unknown),
        ("outside", unknown),
        (
            "unknown_placeholder",
            "Open the site and let it make its requests, then try again.",
        ),
        ("invalid_request", "Check the request arguments."),
        ("disconnect", unknown),
    ] {
        let write = send_write();
        let permission = read_frame(&mut socket).await;
        assert_eq!(permission["type"], "permission");
        write_frame(
            &mut socket,
            json!({"type": "result", "id": permission["id"], "ok": true, "value": {"granted": true}}),
        )
        .await;
        let fetch = read_frame(&mut socket).await;
        assert_eq!(fetch["method"], "POST");
        let status = match problem {
            "permission" => {
                write_frame(
                    &mut socket,
                    json!({"type": "result", "id": fetch["id"], "ok": false, "error": {
                        "code": "origin_not_permitted", "origin": origin,
                    }}),
                )
                .await;
                StatusCode::FORBIDDEN
            }
            "outside" => {
                write_frame(
                    &mut socket,
                    json!({"type": "result", "id": fetch["id"], "ok": true, "value": {
                        "status": 200, "url": "https://outside.example/",
                        "headers": [], "body": "", "truncated": false,
                    }}),
                )
                .await;
                StatusCode::BAD_GATEWAY
            }
            "unknown_placeholder" | "invalid_request" => {
                write_frame(
                    &mut socket,
                    json!({"type": "result", "id": fetch["id"], "ok": false, "error": {
                        "code": problem, "message": expected,
                    }}),
                )
                .await;
                StatusCode::BAD_GATEWAY
            }
            _ => {
                let click = call("browser_click", json!({"tab": 42, "selector": "button"}));
                assert_eq!(read_frame(&mut socket).await["action"], "click");
                socket.close(None).await.unwrap();
                let output = click.await.unwrap();
                assert!(output.is_error);
                assert_eq!(output.value, unknown);
                let (_, card) = timeout(Duration::from_secs(5), cards.recv())
                    .await
                    .unwrap()
                    .unwrap();
                assert!(matches!(card, Card::Form { message, .. }
                    if message.contains("Vérifie son état") && !message.contains("relance la requête")));
                StatusCode::SERVICE_UNAVAILABLE
            }
        };
        let response = write.await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.text().await.unwrap(), expected);
    }
    let entries = journal::page(&database, "shop", None, 0).await.unwrap();
    assert_eq!(entries.len(), 7);
    assert_eq!(
        entries
            .iter()
            .filter(|entry| entry.response_body == unknown)
            .count(),
        3
    );

    assert!(
        services::remove(&database, Some(&store), "shop")
            .await
            .unwrap()
    );
    assert!(matches!(
        imported_header(&database, Some(&store), &allowed, &address_url)
            .await
            .unwrap(),
        Placed::Absent
    ));
    assert_eq!(
        journal::page(&database, "shop", None, 0)
            .await
            .unwrap()
            .len(),
        7
    );
    let site = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::header("cookie", "session=offline"))
        .and(wiremock::matchers::method("GET"))
        .respond_with(wiremock::ResponseTemplate::new(401))
        .expect(1)
        .mount(&site)
        .await;
    wiremock::Mock::given(wiremock::matchers::header("cookie", "session=offline"))
        .and(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(101))
        .expect(1)
        .mount(&site)
        .await;
    let service_origin = Origin::parse(&site.uri()).unwrap();
    let stored = AllowedOrigin {
        service: "offline".into(),
        authority: service_origin.authority(),
        origin: service_origin.to_string(),
        operations: None,
    };
    services::save(&store, stored.clone(), Some("allow"), Some("browser"), None)
        .await
        .unwrap();
    cookies::save(
        &store,
        "offline",
        vec![stored],
        json!({
            "cookies": [{"name": "session", "value": "offline", "domain": "127.0.0.1",
                         "path": "/", "secure": false, "host_only": true}]
        }),
        None,
    )
    .await
    .unwrap();
    let endpoint = format!("http://{address}/s/offline/{}", service_origin.authority());
    let client = reqwest::Client::new();
    let response = client
        .get(&endpoint)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers()["fronde-service-hint"],
        "Export the service cookies again."
    );
    let response = client
        .post(&endpoint)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(response.text().await.unwrap(), unknown);

    let with_authorization = client
        .get(format!(
            "http://{address}/s/{token}/offline/{}",
            service_origin.authority()
        ))
        .bearer_auth("site-token");
    let with_query = client
        .get(format!("{endpoint}?value=%7B%7Bfronde%3Atoken%7D%7D"))
        .bearer_auth(token);
    let with_body = client
        .post(&endpoint)
        .bearer_auth(token)
        .body("{{fronde:token}}");
    let with_header = client
        .get(&endpoint)
        .bearer_auth(token)
        .header("x-value", "{{fronde:token}}");
    for request in [with_authorization, with_query, with_body, with_header] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            response
                .text()
                .await
                .unwrap()
                .contains("browser placeholder")
        );
    }
    site.verify().await;
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}

struct TestJournal(mpsc::UnboundedSender<(RequestId, Card)>);

#[async_trait::async_trait]
impl Journal for TestJournal {
    async fn announce(
        &self,
        _: &str,
        id: RequestId,
        card: &Card,
        _: &Caller,
    ) -> anyhow::Result<u64> {
        self.0.send((id, card.clone())).unwrap();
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

type FakeBrowser =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The answer to the card that asks how long to keep a credential.
fn lifetime(label: &str) -> CardResponse {
    CardResponse::Form {
        values: [(
            "lifetime".to_owned(),
            FieldValue::Choice(ChoiceAnswer {
                selected: vec![label.to_owned()],
                ..Default::default()
            }),
        )]
        .into(),
    }
}

async fn read_frame(socket: &mut FakeBrowser) -> Value {
    let message = timeout(Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

async fn write_frame(socket: &mut FakeBrowser, value: Value) {
    socket
        .send(Message::Text(value.to_string().into()))
        .await
        .unwrap();
}

#[tokio::test]
async fn browser_tools_show_the_install_card_until_a_browser_connects() {
    use fronde_protocol::request::BROWSER_SETUP_PAGE_WITHOUT_PACKAGE;

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("fronde.toml");
    std::fs::write(
        &file,
        r#"
[server]
token = { env = "UNUSED" }
[data]
dir = "data"
timezone = "UTC"
user = "Test"
[memory]
git = false
[browser]
firefox_package = "absent.xpi"
"#,
    )
    .unwrap();
    let configuration = fronde_hub::config::load(&file).unwrap();
    assert_eq!(
        configuration.browser.firefox_package,
        Some(directory.path().join("absent.xpi"))
    );
    fronde_hub::private::prepare_data_dir(&configuration.data.dir).unwrap();
    let database = fronde_db::open(&configuration.data.dir).await.unwrap();
    let (send, mut cards) = mpsc::unbounded_channel();
    let requests = Requests::open(database.clone(), Arc::new(TestJournal(send)))
        .await
        .unwrap();
    let hub = fronde_hub::Hub::start(
        configuration,
        database.clone(),
        vec![],
        Some(requests.clone()),
        None,
        None,
    )
    .await
    .unwrap();
    let hub = Arc::new(hub);
    let browser = Arc::new(Browser::new(database));
    browser.register(&hub);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("ws://{}/ws/browser", listener.local_addr().unwrap());
    let router = browser.clone().router();
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let tabs = || async {
        let context = CallContext {
            caller: Caller::Mcp("test client".into()),
            topic: fronde_hub::mcp::TOPIC.into(),
            turn: None,
            cancelled: tokio_util::sync::CancellationToken::new(),
        };
        let output = hub
            .registry
            .call_as(&context, "browser_tabs", json!({}))
            .await;
        assert!(output.is_error);
        output.value.as_str().unwrap().to_owned()
    };
    let open_cards = || async { requests.pending_before(chrono::Utc::now()).await.unwrap() };

    assert!(tabs().await.starts_with("No browser is paired."));
    let (first, card) = cards.try_recv().unwrap();
    let Card::Form {
        url,
        message,
        fields,
        ..
    } = card
    else {
        panic!("Expected a form card.");
    };
    assert_eq!(url.as_deref(), Some(BROWSER_SETUP_PAGE_WITHOUT_PACKAGE));
    assert!(message.contains("appaire ce navigateur") && fields.is_empty());
    tabs().await;
    assert!(cards.try_recv().is_err(), "an open card is not shown twice");
    assert_eq!(open_cards().await.len(), 1);

    let (mut socket, _) = connect_async(&address).await.unwrap();
    write_frame(
        &mut socket,
        json!({
            "type": "pair", "protocol": 3, "code": browser.pairing_code().await.unwrap(),
            "device": {"name": "Fake browser", "browser": "firefox", "extension_version": "0.1.0"}
        }),
    )
    .await;
    let paired = read_frame(&mut socket).await;
    assert_eq!(paired["type"], "paired");
    // The node ends the card before it reads the next frame.
    write_frame(&mut socket, json!({"type": "ping"})).await;
    assert_eq!(read_frame(&mut socket).await["type"], "pong");
    assert!(open_cards().await.is_empty());

    socket.close(None).await.unwrap();
    while browser.connection(None).await.is_ok() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        tabs()
            .await
            .starts_with("The paired browser is not connected.")
    );
    let (second, card) = cards.try_recv().unwrap();
    assert_ne!(first, second);
    assert!(matches!(card, Card::Form { message, .. } if message.contains("appairé")));

    let (mut socket, _) = connect_async(&address).await.unwrap();
    write_frame(
        &mut socket,
        json!({"type": "hello", "protocol": 3, "device_id": paired["device_id"],
        "device_token": paired["device_token"],
        "device": {"name": "Fake browser", "browser": "firefox", "extension_version": "0.1.0"}}),
    )
    .await;
    assert_eq!(read_frame(&mut socket).await["type"], "welcome");
    write_frame(&mut socket, json!({"type": "ping"})).await;
    assert_eq!(read_frame(&mut socket).await["type"], "pong");
    assert!(open_cards().await.is_empty());
    server.abort();
}

#[test]
fn a_paused_tab_tells_the_agent_to_ask_the_user() {
    let hint = Failure::rejected("paused").hint();
    assert!(hint.contains("Ask them to resume") && hint.contains("Reprendre"));
}

struct WakeThreadControl {
    woken: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl fronde_hub::threads::ThreadControl for WakeThreadControl {
    async fn delegation(&self, _: ThreadId) -> Result<(), fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn providers(
        &self,
        _: ThreadId,
    ) -> Result<Vec<fronde_hub::threads::ProviderModels>, fronde_hub::threads::ThreadError> {
        Ok(Vec::new())
    }

    fn accounts(&self) -> Vec<fronde_hub::threads::AccountStatus> {
        Vec::new()
    }

    async fn start(
        &self,
        _: ThreadId,
        _: Option<u64>,
        _: fronde_hub::threads::NewChild,
    ) -> Result<fronde_hub::threads::Started, fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn send(
        &self,
        _: ThreadId,
        _: Option<u64>,
        _: ThreadId,
        _: String,
    ) -> Result<u64, fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn read(
        &self,
        _: ThreadId,
        _: ThreadId,
        _: u64,
    ) -> Result<fronde_hub::threads::ReadThread, fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn children(
        &self,
        _: ThreadId,
    ) -> Result<(Vec<fronde_hub::threads::Child>, usize), fronde_hub::threads::ThreadError> {
        Ok((Vec::new(), 0))
    }

    async fn cancel(
        &self,
        _: ThreadId,
        _: ThreadId,
        _: Option<String>,
    ) -> Result<bool, fronde_hub::threads::ThreadError> {
        Ok(false)
    }

    async fn organize(
        &self,
        _: ThreadId,
        _: Option<u64>,
        _: ThreadId,
        _: fronde_protocol::Organization,
    ) -> Result<bool, fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn wait(
        &self,
        _: ThreadId,
        _: Option<u64>,
        _: ThreadId,
        _: u64,
        _: Duration,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<fronde_hub::threads::Waited, fronde_hub::threads::ThreadError> {
        Err(fronde_hub::threads::ThreadError::NoSuchThread)
    }

    async fn ask(
        &self,
        _: ThreadId,
        ask: Ask,
    ) -> Result<Option<fronde_requests::Waiter>, fronde_hub::threads::ThreadError> {
        let _ = ask;
        Ok(None)
    }

    async fn is_sub_agent(&self, _: ThreadId) -> bool {
        false
    }

    async fn title(&self, thread: ThreadId) -> Option<String> {
        (thread == ThreadId::MAIN).then(|| "Budget\u{202e} review".to_owned())
    }

    async fn is_owner_turn(&self, _: ThreadId, turn: Option<u64>) -> bool {
        turn.is_some() && !self.woken.load(Ordering::Relaxed)
    }
}

const BANK: &str = "https://bank.example";

struct SecretBrowserBench {
    _directory: tempfile::TempDir,
    _cards: mpsc::UnboundedReceiver<(RequestId, Card)>,
    hub: Arc<fronde_hub::Hub>,
    browser: Arc<Browser>,
    secrets: Arc<fronde_db::secret_store::SecretStore>,
    woken: Arc<AtomicBool>,
    address: String,
    server: tokio::task::JoinHandle<()>,
}

impl SecretBrowserBench {
    async fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("fronde.toml");
        std::fs::write(
            &file,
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
        let configuration = fronde_hub::config::load(&file).unwrap();
        fronde_hub::private::prepare_data_dir(&configuration.data.dir).unwrap();
        let database = fronde_db::open(&configuration.data.dir).await.unwrap();
        let backends = configuration.master_key_backends().unwrap();
        let secrets = Arc::new(fronde_db::secret_store::SecretStore::new(
            database.clone(),
            backends,
        ));
        let (send, cards) = mpsc::unbounded_channel();
        let requests = Requests::open_with(
            database.clone(),
            Arc::new(TestJournal(send)),
            Some(fronde_requests::CardSecrets::new(secrets.clone())),
        )
        .await
        .unwrap();
        let woken = Arc::new(AtomicBool::new(false));
        let threads: Arc<dyn fronde_hub::threads::ThreadControl> = Arc::new(WakeThreadControl {
            woken: woken.clone(),
        });
        let hub = Arc::new(
            fronde_hub::Hub::start(
                configuration,
                database.clone(),
                vec![],
                Some(requests),
                Some(threads),
                None,
            )
            .await
            .unwrap(),
        );
        let browser = Arc::new(Browser::new(database));
        browser.register(&hub);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}/ws/browser", listener.local_addr().unwrap());
        let router = browser.clone().router();
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            _directory: directory,
            _cards: cards,
            hub,
            browser,
            secrets,
            woken,
            address,
            server,
        }
    }

    async fn pair(&self) -> FakeBrowser {
        let code = self.browser.pairing_code().await.unwrap();
        let (mut socket, _) = connect_async(&self.address).await.unwrap();
        write_frame(
            &mut socket,
            json!({
                "type": "pair", "protocol": PROTOCOL_VERSION, "code": code,
                "device": {"name": "Fake browser", "browser": "firefox", "extension_version": "0.1.0"}
            }),
        )
        .await;
        assert_eq!(read_frame(&mut socket).await["type"], "paired");
        socket
    }

    fn context(caller: Caller, topic: &str) -> CallContext {
        CallContext {
            caller,
            topic: topic.into(),
            turn: Some(1),
            cancelled: tokio_util::sync::CancellationToken::new(),
        }
    }

    /// A secret held in memory for `context`, asked for [`BANK`].
    async fn put_secret(
        &self,
        context: &CallContext,
        value: &str,
        lifetime: fronde_db::secret_store::Lifetime,
    ) -> String {
        let fronde_db::secret_store::Kept::Memory { reference, .. } = self
            .secrets
            .put(
                context.secret_scope(),
                None,
                SecretString::from(value),
                lifetime,
            )
            .await
            .unwrap()
        else {
            panic!("expected in-memory secret");
        };
        self.secrets.bind_origin(reference.as_str(), BANK);
        reference.as_str().to_owned()
    }

    /// Calls `browser_type` with the secret `reference` and returns the frame the extension gets.
    async fn dispatched(
        &self,
        socket: &mut FakeBrowser,
        context: &CallContext,
        reference: &str,
    ) -> (
        tokio::task::JoinHandle<fronde_hub::tools::ToolOutput>,
        Value,
    ) {
        let call = self.call_type(
            context.clone(),
            json!({"tab": 42, "selector": "#pw", "secret_ref": reference}),
        );
        let wire = read_frame(socket).await;
        assert_eq!(wire["secret"], true);
        (call, wire)
    }

    /// Whether `reference` still gives its value to `context`; asking does not use it.
    fn still_held(&self, context: &CallContext, reference: &str) -> bool {
        self.secrets
            .reserve(reference, &context.secret_scope())
            .is_ok()
    }

    fn call_type(
        &self,
        context: CallContext,
        arguments: Value,
    ) -> tokio::task::JoinHandle<fronde_hub::tools::ToolOutput> {
        let hub = self.hub.clone();
        tokio::spawn(async move {
            hub.registry
                .call_as(&context, "browser_type", arguments)
                .await
        })
    }
}

#[tokio::test]
async fn browser_request_tab_returns_the_tab_that_the_owner_gives() {
    let bench = SecretBrowserBench::start().await;
    let mut socket = bench.pair().await;
    let call = |context: CallContext, arguments: Value| {
        let hub = bench.hub.clone();
        tokio::spawn(async move {
            hub.registry
                .call_as(&context, "browser_request_tab", arguments)
                .await
        })
    };
    let thread = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");

    let blank = call(thread.clone(), json!({"reason": " "})).await.unwrap();
    assert!(blank.is_error && blank.to_text().contains("short reason"));

    let accepted = call(thread.clone(), json!({"reason": "Read the invoice"}));
    let wire = read_frame(&mut socket).await;
    assert_eq!(wire["type"], "request_tab");
    assert_eq!(wire["reason"], "Read the invoice");
    let from = wire["from"].as_str().unwrap();
    assert!(from.starts_with("Budget") && !from.contains('\u{202e}'));
    let tab = json!({"tab": 7, "url": "https://shop.example/invoice", "title": "Invoice"});
    write_frame(
        &mut socket,
        json!({"type": "result", "id": wire["id"], "ok": true, "value": tab}),
    )
    .await;
    let output = accepted.await.unwrap();
    assert!(!output.is_error);
    assert_eq!(output.value, tab);

    // A thread without a title and an outside client are named too.
    for (caller, name) in [
        (Caller::Thread(ThreadId(2)), "thread 2"),
        (Caller::Mcp("script".into()), "script"),
    ] {
        let context = SecretBrowserBench::context(caller, "conversation");
        let refused = call(context, json!({"reason": "Read it"}));
        let wire = read_frame(&mut socket).await;
        assert_eq!(wire["from"], name);
        write_frame(
            &mut socket,
            json!({"type": "result", "id": wire["id"], "ok": false,
                "error": {"code": "declined", "message": "The person refused."}}),
        )
        .await;
        let refused = refused.await.unwrap();
        assert!(refused.is_error);
        let text = refused.to_text();
        assert!(
            text.contains("refused") && text.contains("browser_open"),
            "{text}"
        );
    }

    let cancelled = call(thread.clone(), json!({"reason": "Read it"}));
    let wire = read_frame(&mut socket).await;
    thread.cancelled.cancel();
    let output = cancelled.await.unwrap();
    assert!(
        output.to_text().contains("did not answer"),
        "{}",
        output.to_text()
    );
    assert_eq!(
        read_frame(&mut socket).await,
        json!({"type": "cancel", "id": wire["id"]})
    );
    bench.server.abort();
}

#[tokio::test]
async fn browser_type_types_secret_ref_once_without_returning_it() {
    use fronde_db::secret_store::Lifetime;

    const SECRET: &str = "canary-browser-secret-8f4e2a";
    let bench = SecretBrowserBench::start().await;
    let mut socket = bench.pair().await;
    let context = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");
    let secret_ref = bench.put_secret(&context, SECRET, Lifetime::Once).await;

    let call = bench.call_type(
        context.clone(),
        json!({"tab": 42, "ref": "e1", "secret_ref": secret_ref, "submit": true}),
    );
    let wire = read_frame(&mut socket).await;
    assert_eq!(wire["type"], "page");
    assert_eq!(wire["action"], "type");
    assert_eq!(wire["tab"], 42);
    assert_eq!(wire["ref"], "e1");
    assert_eq!(wire["text"], SECRET);
    assert_eq!(wire["secret"], true);
    assert_eq!(wire["origin"], BANK);
    assert_eq!(wire["submit"], true);
    assert!(wire.get("secret_ref").is_none(), "{wire}");

    write_frame(
        &mut socket,
        json!({"type": "result", "id": wire["id"], "ok": true, "value": {}}),
    )
    .await;
    let output = call.await.unwrap();
    assert!(!output.is_error, "{}", output.to_text());
    assert!(!output.to_text().contains(SECRET));

    // Single-use 1h reference is consumed on success and refused on reuse.
    let reused = bench
        .call_type(
            context,
            json!({"tab": 42, "ref": "e1", "secret_ref": secret_ref}),
        )
        .await
        .unwrap();
    assert!(reused.is_error);
    let text = reused.to_text();
    assert!(
        text.contains("ask the user again with user_secret"),
        "{text}"
    );
    assert!(!text.contains(SECRET));
    bench.server.abort();
}

#[tokio::test]
async fn browser_type_keeps_secret_ref_when_nothing_was_typed() {
    use fronde_db::secret_store::Lifetime;

    const SECRET: &str = "canary-refusal-secret-3c91d0";
    let bench = SecretBrowserBench::start().await;
    let context = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");
    let secret_ref = bench.put_secret(&context, SECRET, Lifetime::Once).await;

    // Disconnected / unpaired browser refuses before taking the secret.
    let no_browser = bench
        .call_type(
            context.clone(),
            json!({"tab": 42, "selector": "#pw", "secret_ref": secret_ref}),
        )
        .await
        .unwrap();
    assert!(no_browser.is_error);
    assert!(!no_browser.to_text().contains(SECRET));

    let mut socket = bench.pair().await;

    // Argument errors do not consume the secret.
    for args in [
        json!({"tab": 42, "selector": "#pw", "text": "plain", "secret_ref": secret_ref}),
        json!({"tab": 42, "selector": "#pw"}),
        json!({"tab": 42, "secret_ref": secret_ref}),
    ] {
        let invalid = bench.call_type(context.clone(), args).await.unwrap();
        assert!(invalid.is_error);
        assert!(!invalid.to_text().contains(SECRET));
    }

    // Wake turns refuse secret_ref without consuming it.
    bench.woken.store(true, Ordering::Relaxed);
    let wake_refused = bench
        .call_type(
            context.clone(),
            json!({"tab": 42, "selector": "#pw", "secret_ref": secret_ref}),
        )
        .await
        .unwrap();
    assert!(wake_refused.is_error);
    assert!(
        wake_refused
            .to_text()
            .contains("works only in a running turn"),
        "{}",
        wake_refused.to_text()
    );
    bench.woken.store(false, Ordering::Relaxed);

    // So does a call that comes outside any turn, as from a command left in the background.
    let idle = CallContext {
        turn: None,
        ..context.clone()
    };
    let idle_refused = bench
        .call_type(
            idle,
            json!({"tab": 42, "selector": "#pw", "secret_ref": secret_ref}),
        )
        .await
        .unwrap();
    assert!(
        idle_refused
            .to_text()
            .contains("works only in a running turn"),
        "{}",
        idle_refused.to_text()
    );

    // Extension refusals before typing do not consume the single-use reference.
    for error in [
        json!({"code": "no_such_element", "message": "No element e1"}),
        json!({"code": "paused"}),
        json!({"code": "origin_not_permitted", "origin": "https://other.example"}),
        json!({"code": "no_such_tab"}),
        json!({"code": "unsupported"}),
        json!({"code": "invalid_request", "message": "This secret is for https://bank.example, but the tab is on https://other.example."}),
        json!({"code": "tab_moved", "message": "The tab left https://bank.example: take a new snapshot, then try again."}),
    ] {
        let (call, wire) = bench.dispatched(&mut socket, &context, &secret_ref).await;
        write_frame(
            &mut socket,
            json!({"type": "result", "id": wire["id"], "ok": false, "error": error}),
        )
        .await;
        let refused = call.await.unwrap();
        assert!(refused.is_error);
        assert!(!refused.to_text().contains(SECRET));
    }

    // After all refusals, the 1h reference still works once.
    let call = bench.call_type(
        context,
        json!({"tab": 42, "selector": "#pw", "secret_ref": secret_ref}),
    );
    let wire = read_frame(&mut socket).await;
    assert_eq!(wire["text"], SECRET);
    write_frame(
        &mut socket,
        json!({"type": "result", "id": wire["id"], "ok": true, "value": {}}),
    )
    .await;
    assert!(!call.await.unwrap().is_error);
    bench.server.abort();
}

#[tokio::test]
async fn browser_type_consumes_a_dispatched_secret() {
    use fronde_db::secret_store::Lifetime;

    const SECRET: &str = "canary-dispatched-secret-7b21f6";
    let bench = SecretBrowserBench::start().await;
    let mut socket = bench.pair().await;
    let context = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");
    let put = || bench.put_secret(&context, SECRET, Lifetime::Once);

    // The extension answers with an end that may follow the typing.
    for code in ["failed", "timeout", "declined"] {
        let reference = put().await;
        let (call, wire) = bench.dispatched(&mut socket, &context, &reference).await;
        assert!(!bench.still_held(&context, &reference), "in use");
        write_frame(
            &mut socket,
            json!({"type": "result", "id": wire["id"], "ok": false, "error": {"code": code}}),
        )
        .await;
        assert!(call.await.unwrap().is_error);
        assert!(!bench.still_held(&context, &reference), "{code}");
    }

    // The caller gives the call up.
    let reference = put().await;
    let cancelled = CallContext {
        cancelled: tokio_util::sync::CancellationToken::new(),
        ..context.clone()
    };
    let (call, _) = bench.dispatched(&mut socket, &cancelled, &reference).await;
    cancelled.cancelled.cancel();
    assert!(call.await.unwrap().is_error);
    assert!(!bench.still_held(&context, &reference), "cancelled");
    assert_eq!(read_frame(&mut socket).await["type"], "cancel");

    // The call is dropped without an answer.
    let reference = put().await;
    let (call, _) = bench.dispatched(&mut socket, &context, &reference).await;
    call.abort();
    assert!(call.await.unwrap_err().is_cancelled());
    assert!(!bench.still_held(&context, &reference), "dropped");
    assert_eq!(read_frame(&mut socket).await["type"], "cancel");

    // The browser goes away.
    let reference = put().await;
    let (call, _) = bench.dispatched(&mut socket, &context, &reference).await;
    socket.close(None).await.unwrap();
    assert!(call.await.unwrap().is_error);
    assert!(!bench.still_held(&context, &reference), "disconnected");
    bench.server.abort();
}

#[tokio::test]
async fn browser_type_refuses_a_secret_ref_without_an_origin() {
    use fronde_db::secret_store::{Kept, Lifetime};

    let bench = SecretBrowserBench::start().await;
    let _socket = bench.pair().await;
    let context = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");
    let Kept::Memory { reference, .. } = bench
        .secrets
        .put(
            context.secret_scope(),
            None,
            SecretString::from("canary-unbound-secret-1d4c90"),
            Lifetime::Once,
        )
        .await
        .unwrap()
    else {
        panic!("expected in-memory secret");
    };
    let refused = bench
        .call_type(
            context.clone(),
            json!({"tab": 42, "selector": "#pw", "secret_ref": reference.as_str()}),
        )
        .await
        .unwrap();
    assert!(
        refused.to_text().contains("names no origin"),
        "{}",
        refused.to_text()
    );
    assert!(bench.still_held(&context, reference.as_str()));
    bench.server.abort();
}

#[tokio::test]
async fn a_protocol_2_extension_is_refused() {
    let bench = SecretBrowserBench::start().await;
    let code = bench.browser.pairing_code().await.unwrap();
    let (mut socket, _) = connect_async(&bench.address).await.unwrap();
    write_frame(
        &mut socket,
        json!({
            "type": "pair", "protocol": 2, "code": code,
            "device": {"name": "Old browser", "browser": "firefox", "extension_version": "0.1.0"}
        }),
    )
    .await;
    let refused = read_frame(&mut socket).await;
    assert_eq!(refused["type"], "refused");
    assert_eq!(refused["reason"], "unsupported_protocol");
    assert!(bench.browser.connection(None).await.is_err());
    bench.server.abort();
}

#[tokio::test]
async fn browser_type_reuses_day_secret_ref_and_checks_scope() {
    use fronde_db::secret_store::Lifetime;

    const SECRET: &str = "canary-day-secret-9e12a4";
    let bench = SecretBrowserBench::start().await;
    let mut socket = bench.pair().await;
    let owner = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "conversation");
    let day_ref = bench
        .put_secret(&owner, SECRET, Lifetime::For(Duration::from_secs(3600)))
        .await;

    // A foreign thread, a foreign stream, or an unknown reference gets the same refusal.
    let foreign_thread = SecretBrowserBench::context(Caller::Thread(ThreadId(2)), "conversation");
    let foreign_topic = SecretBrowserBench::context(Caller::Thread(ThreadId::MAIN), "thread:2");
    let foreign_mcp = SecretBrowserBench::context(Caller::Mcp("other".into()), "conversation");
    let mut expected_error = None;
    for (ctx, ref_arg) in [
        (foreign_thread, day_ref.as_str()),
        (foreign_topic, day_ref.as_str()),
        (foreign_mcp, day_ref.as_str()),
        (owner.clone(), "sr_AAAAAAAAAAAAAAAAAAAAAA"),
    ] {
        let refused = bench
            .call_type(
                ctx,
                json!({"tab": 42, "selector": "#pw", "secret_ref": ref_arg}),
            )
            .await
            .unwrap();
        assert!(refused.is_error);
        let text = refused.to_text();
        assert!(
            text.contains("ask the user again with user_secret"),
            "{text}"
        );
        assert!(!text.contains(SECRET));
        if let Some(prev) = &expected_error {
            assert_eq!(&text, prev);
        } else {
            expected_error = Some(text);
        }
    }

    // Reusable reference works twice for its owner.
    for _ in 0..2 {
        let call = bench.call_type(
            owner.clone(),
            json!({"tab": 42, "selector": "#pw", "secret_ref": day_ref}),
        );
        let wire = read_frame(&mut socket).await;
        assert_eq!(wire["text"], SECRET);
        assert_eq!(wire["secret"], true);
        write_frame(
            &mut socket,
            json!({"type": "result", "id": wire["id"], "ok": true, "value": {}}),
        )
        .await;
        assert!(!call.await.unwrap().is_error);
    }
    bench.server.abort();
}
