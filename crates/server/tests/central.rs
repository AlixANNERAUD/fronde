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
    let response = post(central, "/auth/reports/publish", "", &cookie).await;
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);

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
