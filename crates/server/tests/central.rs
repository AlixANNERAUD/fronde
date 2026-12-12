//! A node linked to an in-process central: `fronde link`, the connection, and the owner's chat
//! relayed through the central (ADR 0023).

#[path = "support/links.rs"]
mod links;

use fronde_protocol::{CLOSE_SIGNED_OUT, ClientMsg, Event, ServerMsg};
use futures::StreamExt;
use links::*;
use reqwest::StatusCode;
use reqwest::header::{LOCATION, SET_COOKIE};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const INDEX: &str = "<!doctype html><title>Fronde</title>";

async fn sign_in(address: SocketAddr, password: &str) -> String {
    let response = post(
        address,
        "/central/sign-in",
        &format!("name=maman&password={password}"),
        "",
    )
    .await;
    assert_eq!(response.headers()[LOCATION], "/");
    response.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn open_chat(address: SocketAddr, cookie: Option<&str>) -> Socket {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    if let Some(cookie) = cookie {
        request
            .headers_mut()
            .insert("cookie", cookie.parse().unwrap());
    }
    request
        .headers_mut()
        .insert("origin", format!("http://{address}").parse().unwrap());
    timeout(WAIT, tokio_tungstenite::connect_async(request))
        .await
        .unwrap()
        .unwrap()
        .0
}

/// The page, once the node is connected: the central answers 503 until then.
async fn page_when_connected(address: SocketAddr, cookie: &str) -> reqwest::Response {
    timeout(WAIT, async {
        loop {
            let response = get(address, "/", Some(cookie)).await;
            if response.status() != StatusCode::SERVICE_UNAVAILABLE {
                return response;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the node connects to the central")
}

#[tokio::test]
async fn the_owner_chats_with_their_node_through_the_central() {
    let directory = tempfile::tempdir().unwrap();
    let central_config: fronde_central::config::Config = toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\n[data]\ndir = {:?}\n",
        directory.path().join("central").display().to_string()
    ))
    .unwrap();
    let (central, _) = fronde_central::start(central_config.clone()).await.unwrap();
    let db = fronde_central::open(&central_config.data.dir)
        .await
        .unwrap();
    let password = fronde_central::people::add(&db, "maman").await.unwrap();
    let code = fronde_central::nodes::new_code(&db, "maman").await.unwrap();

    // `fronde link` stores the token and writes [central].
    let node_directory = directory.path().join("node");
    std::fs::create_dir_all(&node_directory).unwrap();
    let path = write_config(&node_directory, "Alix");
    let mut out = Vec::new();
    let pairing = fronde::link::Pairing {
        addresses: vec![format!("http://{central}")],
        code: code.clone(),
        name: Some("laptop".into()),
        link_name: Some("maison".into()),
    };
    fronde::link::link(&path, pairing, &mut out).await.unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("linked laptop"), "{out}");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("[links.maison]") && written.contains("token = { stored = \"maison\" }"),
        "{written}"
    );
    assert!(!written.contains(&code));
    let config = fronde_hub::config::load(&path).unwrap();

    let cookie = sign_in(central, &password).await;
    let (node_address, _server) = timeout(
        START,
        fronde::start_with(config, fake_connector(), &site(&node_directory, INDEX)),
    )
    .await
    .unwrap()
    .unwrap();

    // The node's page, without its own password: the central signed its owner in.
    let page = page_when_connected(central, &cookie).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.text().await.unwrap(), INDEX);
    let response = get(node_address, "/", None).await;
    assert_eq!(response.headers()[LOCATION], "/sign-in");
    let response = get(central, "/mcp", Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    // The chat's WebSocket, relayed.
    let mut socket = open_chat(central, Some(&cookie)).await;
    say(
        &mut socket,
        ClientMsg::Hello {
            last_seq: 0,
            log_id: None,
            thread: None,
        },
    )
    .await;
    match next_message(&mut socket).await {
        ServerMsg::Hello {
            user, no_sign_in, ..
        } => {
            assert_eq!(user.as_deref(), Some("Alix"));
            assert!(no_sign_in, "the central signs in, not the node");
        }
        other => panic!("expected the node's hello, got {other:?}"),
    }
    say(
        &mut socket,
        ClientMsg::Send {
            text: "Bonjour".into(),
            thread: None,
            attachments: Vec::new(),
        },
    )
    .await;
    let mut said = String::new();
    loop {
        if let ServerMsg::Entry(entry) = next_message(&mut socket).await {
            match entry.event {
                Event::Assistant { text } => said.push_str(&text),
                Event::TurnEnded { .. } => break,
                _ => {}
            }
        }
    }
    assert_eq!(said, "Bonjour maman !");

    // A file goes to the node and comes back, larger than one HTTP/2 window.
    let bytes = vec![7u8; 3 << 20];
    let upload = |cookie: Option<&str>| {
        let mut request = client()
            .post(format!("http://{central}/ws/attachments?name=big.bin"))
            .header("origin", format!("http://{central}"))
            .body(bytes.clone());
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        timeout(START, request.send())
    };
    let refused = upload(None).await.unwrap().unwrap();
    assert_eq!(refused.headers()[LOCATION], "/central/sign-in");
    let kept = upload(Some(&cookie)).await.unwrap().unwrap();
    assert_eq!(kept.status(), StatusCode::CREATED);
    let kept: serde_json::Value = serde_json::from_slice(&kept.bytes().await.unwrap()).unwrap();
    let path = format!("/ws/attachments/{}", kept["id"].as_str().unwrap());
    let back = get(central, &path, Some(&cookie)).await;
    assert_eq!(back.status(), StatusCode::OK);
    assert_eq!(back.bytes().await.unwrap(), bytes);

    // The node serves the thread's folder through the central too.
    let listing = get(central, "/ws/files/1?path=", Some(&cookie)).await;
    assert_eq!(listing.status(), StatusCode::OK);

    // Without the central's cookie: no page, and the socket is told to sign in.
    let response = get(central, "/", None).await;
    assert_eq!(response.headers()[LOCATION], "/central/sign-in");
    let mut signed_out = open_chat(central, None).await;
    match timeout(WAIT, signed_out.next()).await.unwrap() {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), CLOSE_SIGNED_OUT)
        }
        other => panic!("expected a close frame, got {other:?}"),
    }

    let response = post(central, "/central/sign-out", "", &cookie).await;
    assert_eq!(response.headers()[LOCATION], "/central/sign-in");
    chat_closes(&mut socket, WAIT).await;

    let cookie = sign_in(central, &password).await;
    let mut socket = open_chat(central, Some(&cookie)).await;

    // The password command writes through a separate database connection without a broadcast.
    let password = fronde_central::people::reset(&db, "maman").await.unwrap();
    chat_closes(&mut socket, Duration::from_secs(25)).await;

    let cookie = sign_in(central, &password).await;
    let mut socket = open_chat(central, Some(&cookie)).await;

    // Removal closes the open chat as well as preventing new requests.
    let node = &fronde_central::nodes::of(&db, "maman").await.unwrap()[0];
    let response = post(
        central,
        "/central/remove",
        &format!("node={}", node.id),
        &cookie,
    )
    .await;
    assert_eq!(response.headers()[LOCATION], "/central/");
    chat_closes(&mut socket, WAIT).await;
    let response = get(central, "/", Some(&cookie)).await;
    assert_eq!(response.headers()[LOCATION], "/central/");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn choosing_another_node_does_not_change_the_log_of_a_review() {
    use serde_json::{Value, json};

    let directory = tempfile::tempdir().unwrap();
    let config: fronde_central::config::Config = toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\n[data]\ndir = {:?}\n",
        directory.path().join("central").display().to_string()
    ))
    .unwrap();
    let (central, _) = fronde_central::start(config.clone()).await.unwrap();
    let db = fronde_central::open(&config.data.dir).await.unwrap();
    let password = fronde_central::people::add(&db, "maman").await.unwrap();
    let cookie = sign_in(central, &password).await;
    let mut nodes = Vec::new();
    for name in ["laptop", "desktop"] {
        let home = directory.path().join(name);
        std::fs::create_dir(&home).unwrap();
        let path = write_config(&home, name);
        let code = fronde_central::nodes::new_code(&db, "maman").await.unwrap();
        fronde::link::link(
            &path,
            fronde::link::Pairing {
                addresses: vec![format!("http://{central}")],
                code,
                name: Some(name.into()),
                link_name: Some("home".into()),
            },
            &mut Vec::new(),
        )
        .await
        .unwrap();
        let config = fronde_hub::config::load(&path).unwrap();
        let (_, server) = timeout(
            START,
            fronde::start_with(config.clone(), fake_connector(), &site(&home, INDEX)),
        )
        .await
        .unwrap()
        .unwrap();
        let registered = fronde_central::nodes::of(&db, "maman").await.unwrap();
        let id = &registered.iter().find(|node| node.name == name).unwrap().id;
        let selection = post(central, "/central/open", &format!("node={id}"), &cookie).await;
        assert_eq!(selection.headers()[LOCATION], "/");
        let selected = format!("{cookie}; {}", first_cookie(&selection));
        assert_eq!(page_when_connected(central, &selected).await.status(), 200);
        let mut socket = open_chat(central, Some(&selected)).await;
        let log_id = review_log(&mut socket, name).await;
        let data = fronde_db::open(&config.data.dir).await.unwrap();

        // Both nodes have the same thread and review number, but different observations.
        let binding = json!({"thread":1,"checkout_dev":0,"checkout_ino":0});
        let file = json!({
            "path": format!("{name}.rs"), "change": "added",
            "patch": "@@ -0,0 +1 @@\n+fixture\n", "additions":1, "deletions":0
        });
        let detail = json!({"seq":7,"files":[file],"partial":false});
        let index = json!([{"seq":7,"files":1,"additions":1,"deletions":0,"partial":false}]);
        let scope = format!("turn-changes:1:{log_id}");
        for (area, key, value) in [
            ("git-tasks", "1", binding),
            (&scope, "index", index),
            (&scope, "7", detail),
        ] {
            fronde_db::kv::set(&data, area, key, serde_json::to_vec(&value).unwrap(), None)
                .await
                .unwrap();
        }
        let list = get(
            central,
            &format!("/ws/files/1/changes?log_id={log_id}"),
            Some(&selected),
        )
        .await;
        assert_eq!(list.status(), 200);
        assert_eq!(list.json::<Value>().await.unwrap()["turns"][0]["seq"], 7);
        let detail = get(
            central,
            &format!("/ws/files/1/changes/7?log_id={log_id}"),
            Some(&selected),
        )
        .await;
        assert_eq!(detail.status(), 200);
        assert_eq!(
            detail.json::<Value>().await.unwrap()["files"][0]["path"],
            format!("{name}.rs")
        );
        nodes.push((selected, log_id, socket, server));
    }
    let [first, second] = nodes.as_mut_slice() else {
        unreachable!()
    };
    assert_ne!(first.1, second.1);
    // The second tab chose a different node, but the first tab's WebSocket did not move.
    assert_eq!(review_log(&mut first.2, "laptop").await, first.1);
    for path in ["/ws/files/1/changes", "/ws/files/1/changes/7"] {
        let request = format!("{path}?log_id={}", first.1);
        let refused = get(central, &request, Some(&second.0)).await;
        assert_eq!(refused.status(), 404, "{path}");
        assert_eq!(refused.headers()["cache-control"], "no-store");
        assert!(refused.bytes().await.unwrap().is_empty());
        assert_eq!(get(central, &request, Some(&first.0)).await.status(), 200);
    }
}

async fn review_log(socket: &mut Socket, name: &str) -> String {
    say(
        socket,
        ClientMsg::Hello {
            last_seq: 0,
            log_id: None,
            thread: None,
        },
    )
    .await;
    loop {
        if let ServerMsg::Hello { user, log_id, .. } = next_message(socket).await {
            assert_eq!(user.as_deref(), Some(name));
            return log_id;
        }
    }
}

/// A node that an earlier version linked has `[central]` and a token stored for the central's
/// address.
#[tokio::test]
async fn a_central_table_that_was_written_before_keeps_working() {
    let directory = tempfile::tempdir().unwrap();
    let central_config: fronde_central::config::Config = toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\n[data]\ndir = {:?}\n",
        directory.path().join("central").display().to_string()
    ))
    .unwrap();
    let (central, _) = fronde_central::start(central_config.clone()).await.unwrap();
    let db = fronde_central::open(&central_config.data.dir)
        .await
        .unwrap();
    let password = fronde_central::people::add(&db, "maman").await.unwrap();
    let code = fronde_central::nodes::new_code(&db, "maman").await.unwrap();
    let request = serde_json::json!({
        "code": code,
        "node_id": uuid::Uuid::new_v4().to_string(),
        "name": "laptop",
        "platform": "linux",
    });
    let paired: fronde_protocol::node::PairResponse = serde_json::from_slice(
        &client()
            .post(format!("http://{central}/node/pair"))
            .header("content-type", "application/json")
            .body(request.to_string())
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap(),
    )
    .unwrap();

    let node_directory = directory.path().join("node");
    std::fs::create_dir_all(&node_directory).unwrap();
    let path = write_config(&node_directory, "Alix");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!(
        "[central]\nurl = \"http://{central}\"\ntoken = {{ stored = \"central\" }}\n"
    ));
    fronde_hub::private::write(&path, &text).unwrap();
    let config = fronde_hub::config::load(&path).unwrap();
    fronde_hub::private::prepare_data_dir(&config.data.dir).unwrap();
    let node_db = fronde_db::open(&config.data.dir).await.unwrap();
    fronde_db::secrets::store(
        &node_db,
        &config.master_key_backends().unwrap(),
        "central",
        "central",
        &format!("http://{central}"),
        &paired.token.into(),
    )
    .await
    .unwrap();
    node_db.close().await.unwrap();

    let cookie = sign_in(central, &password).await;
    let (_, _server) = timeout(
        START,
        fronde::start_with(config, fake_connector(), &site(&node_directory, INDEX)),
    )
    .await
    .unwrap()
    .unwrap();
    let page = page_when_connected(central, &cookie).await;
    assert_eq!(page.text().await.unwrap(), INDEX);
}

/// A request to `address` as a browser behind the TLS proxy sends it for `host`.
async fn request_for(
    address: SocketAddr,
    host: &str,
    path: &str,
    cookie: Option<&str>,
    body: Option<&str>,
) -> reqwest::Response {
    let url = format!("http://{address}{path}");
    let mut request = match body {
        Some(body) => client()
            .post(url)
            .header("origin", format!("https://{host}"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body.to_owned()),
        // As a browser says for the central's redirect to a node's origin.
        None => client().get(url).header("sec-fetch-site", "same-site"),
    };
    request = request.header("host", host);
    if let Some(cookie) = cookie {
        request = request.header("cookie", cookie);
    }
    timeout(WAIT, request.send()).await.unwrap().unwrap()
}

/// The `name=value` of the first cookie that `response` sets.
fn first_cookie(response: &reqwest::Response) -> String {
    response.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

/// The chat of the node on its own origin.
async fn open_node_chat(address: SocketAddr, host: &str, cookie: &str) -> Socket {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("host", host.parse().unwrap());
    headers.insert("cookie", cookie.parse().unwrap());
    headers.insert("origin", format!("https://{host}").parse().unwrap());
    timeout(WAIT, tokio_tungstenite::connect_async(request))
        .await
        .unwrap()
        .unwrap()
        .0
}

/// With `node_domain`, the node has an origin of its own: it gets its service worker there, and
/// the central opens it with a hand-over. `localhost` is the domain, so that the node reaches the
/// central by name.
#[tokio::test]
async fn the_owner_chats_with_their_node_on_its_own_origin() {
    let directory = tempfile::tempdir().unwrap();
    let central_config: fronde_central::config::Config = toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\nsecure_cookie = true\nnode_domain = \"localhost\"\n\
         [data]\ndir = {:?}\n",
        directory.path().join("central").display().to_string()
    ))
    .unwrap();
    let (central, _) = fronde_central::start(central_config.clone()).await.unwrap();
    let db = fronde_central::open(&central_config.data.dir)
        .await
        .unwrap();
    let password = fronde_central::people::add(&db, "maman").await.unwrap();
    let code = fronde_central::nodes::new_code(&db, "maman").await.unwrap();

    let node_directory = directory.path().join("node");
    std::fs::create_dir_all(&node_directory).unwrap();
    let path = write_config(&node_directory, "Alix");
    let pairing = fronde::link::Pairing {
        addresses: vec![format!("http://localhost:{}", central.port())],
        code,
        name: Some("laptop".into()),
        link_name: Some("maison".into()),
    };
    fronde::link::link(&path, pairing, &mut Vec::new())
        .await
        .unwrap();
    let config = fronde_hub::config::load(&path).unwrap();
    let (_, _server) = timeout(
        START,
        fronde::start_with(config, fake_connector(), &site(&node_directory, INDEX)),
    )
    .await
    .unwrap()
    .unwrap();
    let node = fronde_central::nodes::of(&db, "maman").await.unwrap()[0]
        .id
        .clone();
    let apex = format!("localhost:{}", central.port());
    let host = format!("{node}.localhost:{}", central.port());

    let sign_in = async || {
        let body = format!("name=maman&password={}", *password);
        let response = request_for(central, &apex, "/central/sign-in", None, Some(&body)).await;
        first_cookie(&response)
    };
    let open = async |cookie: &str| {
        let body = format!("node={node}");
        let response =
            request_for(central, &apex, "/central/open", Some(cookie), Some(&body)).await;
        let address = response.headers()[LOCATION].to_str().unwrap();
        let path = address
            .strip_prefix(&format!("https://{host}"))
            .unwrap()
            .to_owned();
        let response = request_for(central, &host, &path, None, None).await;
        assert_eq!(response.headers()[LOCATION], "/");
        first_cookie(&response)
    };

    let cookie = sign_in().await;
    let session = open(&cookie).await;
    let page = timeout(WAIT, async {
        loop {
            let response = request_for(central, &host, "/", Some(&session), None).await;
            if response.status() != StatusCode::SERVICE_UNAVAILABLE {
                return response;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the node connects to the central");
    assert_eq!(page.status(), StatusCode::OK);
    // Nothing of the node sets a cookie, and the page cannot be framed.
    assert!(page.headers().get(SET_COOKIE).is_none());
    assert!(
        page.headers()
            .get_all("content-security-policy")
            .iter()
            .any(|value| value == "frame-ancestors 'none'")
    );
    assert_eq!(page.text().await.unwrap(), INDEX);

    // The node's service worker, as a browser asks for its script.
    let worker = timeout(
        WAIT,
        client()
            .get(format!("http://{central}/sw.js"))
            .header("host", &host)
            .header("cookie", &session)
            .header("service-worker", "script")
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(worker.status(), StatusCode::OK);
    assert_eq!(worker.text().await.unwrap(), "// worker");

    let mut socket = open_node_chat(central, &host, &session).await;
    let log_id = review_log(&mut socket, "Alix").await;

    // Neither the central's own cookie nor no cookie opens a node's review endpoints.
    for (path, status) in [
        ("/ws/files/1/changes", StatusCode::OK),
        ("/ws/files/1/changes/1", StatusCode::NOT_FOUND),
    ] {
        let path = &format!("{path}?log_id={log_id}");
        for absent in [None, Some(cookie.as_str())] {
            let refused = request_for(central, &host, path, absent, None).await;
            assert_eq!(refused.headers()[LOCATION], "/sign-in", "{path}");
        }
        let allowed = request_for(central, &host, path, Some(&session), None).await;
        assert_eq!(allowed.status(), status, "{path}");
        if status == StatusCode::OK {
            assert_eq!(
                allowed.json::<serde_json::Value>().await.unwrap(),
                serde_json::json!({"project":false,"turns":[]})
            );
        }
    }

    // Signing out on the central closes the chat and ends the session of the origin.
    let response = request_for(central, &apex, "/central/sign-out", Some(&cookie), Some("")).await;
    assert_eq!(response.headers()[LOCATION], "/central/sign-in");
    chat_closes(&mut socket, WAIT).await;
    let response = request_for(central, &host, "/", Some(&session), None).await;
    assert_eq!(response.headers()[LOCATION], "/sign-in");
    let response = request_for(central, &host, "/ws/files/1/changes", Some(&session), None).await;
    assert_eq!(response.headers()[LOCATION], "/sign-in");
    let mut signed_out = open_node_chat(central, &host, &session).await;
    match timeout(WAIT, signed_out.next()).await.unwrap() {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), CLOSE_SIGNED_OUT)
        }
        other => panic!("expected a close frame, got {other:?}"),
    }

    // Removal closes the open chat as well as preventing new requests.
    let cookie = sign_in().await;
    let session = open(&cookie).await;
    let mut socket = open_node_chat(central, &host, &session).await;
    let body = format!("node={node}");
    let response = request_for(
        central,
        &apex,
        "/central/remove",
        Some(&cookie),
        Some(&body),
    )
    .await;
    assert_eq!(response.headers()[LOCATION], "/central/");
    chat_closes(&mut socket, WAIT).await;
    let response = request_for(central, &host, "/", Some(&session), None).await;
    assert_eq!(response.headers()[LOCATION], "/sign-in");
}
