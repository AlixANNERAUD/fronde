//! Two in-process nodes: one links to the other, and the owner opens it from there (ADR 0025).

#[path = "support/links.rs"]
mod links;

use chrono::Utc;
use fronde_protocol::{CLOSE_SIGNED_OUT, ClientMsg, Event, ServerMsg};
use futures::StreamExt;
use links::*;
use reqwest::StatusCode;
use reqwest::header::{LOCATION, SET_COOKIE};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const DESKTOP: &str = "<!doctype html><title>Desktop</title>";
const LAPTOP: &str = "<!doctype html><title>Laptop</title>";
/// [`PASSWORD`] as a form sends it.
const SIGN_IN: &str = "password=the+node%27s+own+password";

struct Node {
    address: SocketAddr,
    server: JoinHandle<()>,
}

/// The configuration of a node in `directory/name`.
fn prepare(directory: &Path, name: &str) -> PathBuf {
    let node = directory.join(name);
    std::fs::create_dir_all(&node).unwrap();
    write_config(&node, name)
}

async fn start(config: &Path, index: &str) -> Node {
    let directory = config.parent().unwrap();
    let loaded = fronde_hub::config::load(config).unwrap();
    let (address, server) = timeout(
        WAIT,
        fronde::start_with(loaded, fake_connector(), &site(directory, index)),
    )
    .await
    .unwrap()
    .unwrap();
    Node { address, server }
}

async fn sign_in(address: SocketAddr) -> String {
    let response = post(address, "/auth/sign-in", SIGN_IN, "").await;
    assert_eq!(response.headers()[LOCATION], "/");
    response.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn json(response: reqwest::Response) -> Value {
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}

async fn new_code(address: SocketAddr, cookie: &str) -> String {
    let answer = json(post(address, "/auth/machines/code", "", cookie).await).await;
    answer["code"].as_str().unwrap().to_owned()
}

/// `/auth/machines`, once `ready` holds for it.
async fn machines_when(address: SocketAddr, cookie: &str, ready: impl Fn(&Value) -> bool) -> Value {
    let mut last = Value::Null;
    let found = timeout(WAIT, async {
        loop {
            last = json(get(address, "/auth/machines", Some(cookie)).await).await;
            if ready(&last) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "{last}");
    last
}

async fn link(config: &Path, addresses: &[String], code: &str) -> anyhow::Result<()> {
    let pairing = fronde::link::Pairing {
        addresses: addresses.to_vec(),
        code: code.to_owned(),
        name: Some("laptop".into()),
        link_name: Some("desktop".into()),
    };
    fronde::link::link(config, pairing, &mut Vec::new()).await
}

/// An address of this machine where nothing listens.
async fn dead_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
}

/// The `name=value` of the cookie `name` that `response` sets.
fn set_cookie(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with(&format!("{name}=")))
        .expect("the cookie")
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

async fn hello(socket: &mut Socket) -> (Option<String>, bool) {
    say(
        socket,
        ClientMsg::Hello {
            last_seq: 0,
            log_id: None,
            thread: None,
        },
    )
    .await;
    match next_message(socket).await {
        ServerMsg::Hello {
            user, no_sign_in, ..
        } => (user, no_sign_in),
        other => panic!("expected a hello, got {other:?}"),
    }
}

#[tokio::test]
async fn the_owner_opens_a_paired_machine_through_their_node() {
    let directory = tempfile::tempdir().unwrap();
    let desktop_config = prepare(directory.path(), "Desktop");
    let desktop = start(&desktop_config, DESKTOP).await;
    let address = desktop.address;
    let session = sign_in(address).await;

    let refused = post(address, "/auth/machines/code", "", "").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let code = new_code(address, &session).await;

    // The first address does not answer: the pairing goes through the second.
    let laptop_config = prepare(directory.path(), "Laptop");
    let dead = dead_address().await;
    let addresses = [format!("http://{dead}"), format!("http://{address}")];
    link(&laptop_config, &addresses, &code).await.unwrap();
    let written = std::fs::read_to_string(&laptop_config).unwrap();
    assert!(written.contains("[links.desktop]"), "{written}");
    assert!(!written.contains(&code));

    // The code is used once; a wrong one and an expired one are refused.
    let database = fronde_db::open(&desktop_config.with_file_name("data"))
        .await
        .unwrap();
    fronde_db::peers::add_code(
        &database,
        &fronde_link::pairing::code_digest("EXPD-0000-0000"),
        Utc::now() - chrono::Duration::seconds(1),
    )
    .await
    .unwrap();
    for refused in [code.as_str(), "AAAA-AAAA-AAAA", "EXPD-0000-0000"] {
        let error = link(&laptop_config, &addresses[1..], refused)
            .await
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("wrong, used or expired"),
            "{error:#}"
        );
    }
    assert_eq!(std::fs::read_to_string(&laptop_config).unwrap(), written);

    let laptop = start(&laptop_config, LAPTOP).await;
    let list = machines_when(address, &session, |list| {
        list["peers"][0]["connected"] == true
    })
    .await;
    assert_eq!(list["can_open"], true);
    assert_eq!(list["peers"][0]["name"], "laptop");
    assert_eq!(list["peers"][0]["route"], address.to_string());
    let id = list["peers"][0]["id"].as_str().unwrap().to_owned();
    let laptop_session = sign_in(laptop.address).await;
    let list = machines_when(laptop.address, &laptop_session, |list| {
        list["links"][0]["active"] == format!("http://{address}")
    })
    .await;
    assert_eq!(list["links"][0]["name"], "desktop");
    assert_eq!(list["links"][0]["routes"].as_array().unwrap().len(), 2);

    // Open the laptop from the desktop's pages.
    let opened = post(address, &format!("/auth/machines/{id}/open"), "", &session).await;
    assert_eq!(opened.status(), StatusCode::NO_CONTENT);
    let peer = set_cookie(&opened, "fronde_peer");
    assert_eq!(
        set_cookie(&opened, "fronde_peer_name"),
        "fronde_peer_name=laptop"
    );
    let cookies = format!("{session}; {peer}");
    let page = get(address, "/", Some(&cookies)).await;
    assert_eq!(page.text().await.unwrap(), LAPTOP);
    // A service worker would answer with the files of one node in front of the other.
    let worker = get(address, "/sw.js", Some(&cookies)).await;
    assert_eq!(worker.status(), StatusCode::NOT_FOUND);
    let worker = get(address, "/sw.js", Some(&session)).await;
    assert_eq!(worker.status(), StatusCode::OK);
    // The cookie alone opens nothing.
    let page = get(address, "/", Some(&peer)).await;
    assert_eq!(page.headers()[LOCATION], "/sign-in");
    // `/mcp` stays this node's, and it takes only tokens.
    let tools = get(address, "/mcp", Some(&cookies)).await;
    assert_eq!(tools.status(), StatusCode::UNAUTHORIZED);
    // The laptop's own machines, with no relay beyond it.
    let relayed = json(get(address, "/auth/machines", Some(&cookies)).await).await;
    assert_eq!(relayed["can_open"], false);
    assert_eq!(relayed["links"][0]["name"], "desktop");
    let chained = post(address, &format!("/auth/machines/{id}/open"), "", &cookies).await;
    assert_eq!(chained.status(), StatusCode::FORBIDDEN);

    // The chat is the laptop's, without its password.
    let mut socket = open_chat(address, Some(&cookies)).await;
    assert_eq!(hello(&mut socket).await, (Some("Laptop".into()), true));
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
    let mut signed_out = open_chat(address, Some(&peer)).await;
    match timeout(WAIT, signed_out.next()).await.unwrap() {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), CLOSE_SIGNED_OUT)
        }
        other => panic!("expected a close frame, got {other:?}"),
    }

    // Back to this node.
    let left = get(address, "/auth/machines/local", Some(&cookies)).await;
    assert_eq!(left.headers()[LOCATION], "/");
    assert_eq!(set_cookie(&left, "fronde_peer"), "fronde_peer=");
    let page = get(address, "/", Some(&session)).await;
    assert_eq!(page.text().await.unwrap(), DESKTOP);

    // Signing out on this node closes the relayed chat.
    post(address, "/auth/sign-out", "", &session).await;
    chat_closes(&mut socket, WAIT).await;

    // Removing the machine closes it too, and the browser is back on this node.
    let mut socket = open_chat(address, Some(&cookies)).await;
    assert_eq!(hello(&mut socket).await, (Some("Laptop".into()), true));
    let removed = post(
        address,
        &format!("/auth/machines/{id}/remove"),
        "",
        &session,
    )
    .await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    chat_closes(&mut socket, WAIT).await;
    let page = get(address, "/", Some(&cookies)).await;
    assert_eq!(page.text().await.unwrap(), DESKTOP);
    machines_when(laptop.address, &laptop_session, |list| {
        list["links"][0]["problem"] == "refused"
    })
    .await;
    laptop.server.abort();
    desktop.server.abort();
}

#[tokio::test]
async fn a_machine_that_is_off_shows_the_way_back() {
    let directory = tempfile::tempdir().unwrap();
    let desktop_config = prepare(directory.path(), "Desktop");
    let desktop = start(&desktop_config, DESKTOP).await;
    let address = desktop.address;
    let session = sign_in(address).await;
    let laptop_config = prepare(directory.path(), "Laptop");
    // `fronde pair code`, while the node runs.
    let mut out = Vec::new();
    fronde::peers::pairing_code(
        &fronde_hub::config::load(&desktop_config).unwrap(),
        &mut out,
    )
    .await
    .unwrap();
    let out = String::from_utf8(out).unwrap();
    let code = out.lines().next().unwrap();
    link(&laptop_config, &[format!("http://{address}")], code)
        .await
        .unwrap();
    let laptop = start(&laptop_config, LAPTOP).await;
    let list = machines_when(address, &session, |list| {
        list["peers"][0]["connected"] == true
    })
    .await;
    let id = list["peers"][0]["id"].as_str().unwrap().to_owned();
    let opened = post(address, &format!("/auth/machines/{id}/open"), "", &session).await;
    let cookies = format!("{session}; {}", set_cookie(&opened, "fronde_peer"));

    laptop.server.abort();
    machines_when(address, &session, |list| {
        list["peers"][0]["connected"] == false
    })
    .await;
    let page = get(address, "/", Some(&cookies)).await;
    assert_eq!(page.status(), StatusCode::SERVICE_UNAVAILABLE);
    let page = page.text().await.unwrap();
    assert!(page.contains("laptop est hors ligne"), "{page}");
    assert!(page.contains("/auth/machines/local"), "{page}");
    desktop.server.abort();
}

/// Passes each connection to `target` until its task stops, which closes them all.
async fn forwarder(address: SocketAddr, target: SocketAddr) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind(address).await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            let (mut incoming, _) = listener.accept().await.unwrap();
            connections.spawn(async move {
                let mut outgoing = TcpStream::connect(target).await?;
                tokio::io::copy_bidirectional(&mut incoming, &mut outgoing).await
            });
        }
    });
    (address, task)
}

async fn stop(task: JoinHandle<()>) {
    task.abort();
    let _ = task.await;
}

#[tokio::test]
async fn a_link_falls_back_to_the_next_route_and_returns_to_the_first() {
    let directory = tempfile::tempdir().unwrap();
    let desktop_config = prepare(directory.path(), "Desktop");
    let desktop = start(&desktop_config, DESKTOP).await;
    let session = sign_in(desktop.address).await;
    let any: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let (first, first_task) = forwarder(any, desktop.address).await;
    let (second, second_task) = forwarder(any, desktop.address).await;

    let laptop_config = prepare(directory.path(), "Laptop");
    let code = new_code(desktop.address, &session).await;
    let addresses = [format!("http://{first}"), format!("http://{second}")];
    link(&laptop_config, &addresses, &code).await.unwrap();
    let laptop = start(&laptop_config, LAPTOP).await;
    let through = |route: SocketAddr| {
        move |list: &Value| {
            list["peers"][0]["connected"] == true && list["peers"][0]["route"] == route.to_string()
        }
    };
    machines_when(desktop.address, &session, through(first)).await;

    stop(first_task).await;
    machines_when(desktop.address, &session, through(second)).await;

    // The first route answers again: the node takes it at its next connection.
    let (_, first_task) = forwarder(first, desktop.address).await;
    stop(second_task).await;
    machines_when(desktop.address, &session, through(first)).await;
    let laptop_session = sign_in(laptop.address).await;
    machines_when(laptop.address, &laptop_session, |list| {
        list["links"][0]["active"] == format!("http://{first}")
    })
    .await;

    first_task.abort();
    laptop.server.abort();
    desktop.server.abort();
}

#[test]
fn routes_are_added_and_removed() {
    let directory = tempfile::tempdir().unwrap();
    let path = prepare(directory.path(), "Laptop");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(
        "[central]\nurl = \"https://central.example\"\ntoken = { stored = \"central\" }\n",
    );
    fronde_hub::private::write(&path, &text).unwrap();
    let routes = || {
        let links = fronde_hub::config::load(&path).unwrap().links();
        assert_eq!(links.len(), 1);
        links[0]
            .routes
            .iter()
            .map(|route| route.to_string())
            .collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    fronde::link::add_route(&path, "central", "http://192.168.1.10:8485", &mut out).unwrap();
    assert_eq!(
        routes(),
        ["https://central.example/", "http://192.168.1.10:8485/"]
    );
    for refused in [
        fronde::link::add_route(&path, "central", "http://192.168.1.10:8485", &mut out),
        fronde::link::add_route(&path, "central", "http://public.example", &mut out),
        fronde::link::add_route(&path, "other", "https://other.example", &mut out),
        fronde::link::remove_route(&path, "central", "https://other.example", &mut out),
    ] {
        assert!(refused.is_err());
    }
    fronde::link::remove_route(&path, "central", "https://central.example", &mut out).unwrap();
    assert_eq!(routes(), ["http://192.168.1.10:8485/"]);
    let error = fronde::link::remove_route(&path, "central", "http://192.168.1.10:8485", &mut out)
        .unwrap_err();
    assert!(error.to_string().contains("only route"), "{error}");
}
