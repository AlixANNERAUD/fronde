//! A node linked to an in-process central: `fronde link`, the connection, and the owner's chat
//! relayed through the central (ADR 0023).

use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::Connector;
use fronde_agent::fake::{FakeScript, fake_agent, text_chunk};
use fronde_protocol::{CLOSE_SIGNED_OUT, ClientMsg, Event, ServerMsg};
use futures::{SinkExt, StreamExt};
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);
const INDEX: &str = "<!doctype html><title>Fronde</title>";

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A node configuration with a password of its own, in `dir/fronde.toml`.
fn write_config(dir: &Path) -> PathBuf {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(dir.join("password"), "the node's own password").unwrap();
    let toml = "[server]\nlisten = \"127.0.0.1:0\"\ntoken = { file = \"token\" }\n[data]\ndir = \"data\"\ntimezone = \"Europe/Paris\"\nuser = \"Alix\"\n[memory]\ngit = false\n[secrets]\nmaster_key = { file = \"master.key\" }\n[agent]\nenv = { FRONDE_TEST = \"1\" }\n[web]\npassword = { file = \"password\" }\n";
    let path = dir.join("fronde.toml");
    fronde_hub::private::write(&path, toml).unwrap();
    path
}

fn fake_connector() -> Connector {
    let script = FakeScript {
        updates: vec![text_chunk("Bonjour "), text_chunk("maman !")],
        ..FakeScript::default()
    };
    Arc::new(move |spec: &AgentSpec, resume, events| {
        let (spec, script) = (spec.clone(), script.clone());
        Box::pin(async move {
            let (transport, _handle) = fake_agent(script);
            AgentClient::connect(transport, &spec, resume, events).await
        })
    })
}

fn site(dir: &Path) -> PathBuf {
    let site = dir.join("site");
    std::fs::create_dir_all(site.join("assets")).unwrap();
    std::fs::write(site.join("index.html"), INDEX).unwrap();
    site
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

async fn get(address: SocketAddr, path: &str, cookie: Option<&str>) -> reqwest::Response {
    let mut request = client().get(format!("http://{address}{path}"));
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    timeout(WAIT, request.send()).await.unwrap().unwrap()
}

async fn post(address: SocketAddr, path: &str, body: &str, cookie: &str) -> reqwest::Response {
    timeout(
        WAIT,
        client()
            .post(format!("http://{address}{path}"))
            .header(ORIGIN, format!("http://{address}"))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(COOKIE, cookie)
            .body(body.to_owned())
            .send(),
    )
    .await
    .unwrap()
    .unwrap()
}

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

async fn say(socket: &mut Socket, message: ClientMsg) {
    let json = serde_json::to_string(&message).unwrap();
    timeout(WAIT, socket.send(Message::text(json)))
        .await
        .unwrap()
        .unwrap();
}

async fn next_message(socket: &mut Socket) -> ServerMsg {
    loop {
        let message = timeout(WAIT, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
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
    let path = write_config(&node_directory);
    let mut out = Vec::new();
    fronde::central::link(
        &path,
        &format!("http://{central}"),
        &code,
        Some("laptop".into()),
        &mut out,
    )
    .await
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("linked laptop"), "{out}");
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.contains("token = { stored = \"central\" }"),
        "{written}"
    );
    assert!(!written.contains(&code));
    let config = fronde_hub::config::load(&path).unwrap();

    let cookie = sign_in(central, &password).await;
    let (node_address, _server) = timeout(
        WAIT,
        fronde::start_with(config, fake_connector(), &site(&node_directory)),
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

async fn chat_closes(socket: &mut Socket, wait: Duration) {
    timeout(wait, async {
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
    })
    .await
    .expect("the central closes the browser socket");
}
