//! Two in-process nodes: one links to the other, and the owner opens it from there (ADR 0025).

#[path = "support/links.rs"]
mod links;

use chrono::Utc;
use fronde_protocol::{CLOSE_SIGNED_OUT, ClientMsg, Event, ServerMsg};
use futures::StreamExt;
use links::*;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, SET_COOKIE};
use serde_json::Value;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};

const DESKTOP: &str = "<!doctype html><title>Desktop</title>";
const LAPTOP: &str = "<!doctype html><title>Laptop</title>";
// Exercise the real interface's opt-in so a change to its opening tag cannot disable it silently.
const NEW_CHAT: &str = include_str!("../../../interface/index.html");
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
        START,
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

/// A browser on the origin `host` of a machine: the connection goes to `address`, as
/// `*.localhost` does.
struct Origin<'a> {
    address: SocketAddr,
    host: &'a str,
}

impl Origin<'_> {
    async fn get(&self, path: &str, cookie: Option<&str>) -> reqwest::Response {
        let mut request = client()
            .get(format!("http://{}{path}", self.address))
            .header(HOST, self.host);
        if let Some(cookie) = cookie {
            request = request.header(COOKIE, cookie);
        }
        timeout(WAIT, request.send()).await.unwrap().unwrap()
    }

    async fn post(&self, path: &str, cookie: &str) -> reqwest::Response {
        let request = client()
            .post(format!("http://{}{path}", self.address))
            .header(HOST, self.host)
            .header(ORIGIN, format!("http://{}", self.host))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(COOKIE, cookie);
        timeout(WAIT, request.send()).await.unwrap().unwrap()
    }
}

/// All uploads to this machine go through the same HTTP/2 link.
async fn parallel_uploads_share_one_link(machine: &Origin<'_>, cookie: &str, store: &Path) {
    let slots = fronde_protocol::MAX_ATTACHMENTS;
    let (release, waiting) = tokio::sync::watch::channel(false);
    let post = || {
        client()
            .post(format!(
                "http://{}/ws/attachments?name=parallel.bin",
                machine.address
            ))
            .header(HOST, machine.host)
            .header(ORIGIN, format!("http://{}", machine.host))
            .header(COOKIE, cookie)
    };
    let mut uploads = JoinSet::new();
    for _ in 0..slots {
        let mut waiting = waiting.clone();
        let tail = Box::pin(futures::stream::once(async move {
            waiting.changed().await.unwrap();
            Ok::<_, std::io::Error>(vec![7u8; 64 << 10])
        }));
        let beginning = futures::stream::iter([Ok(vec![1u8])]);
        let request = post().body(reqwest::Body::wrap_stream(beginning.chain(tail)));
        uploads.spawn(request.send());
    }
    timeout(WAIT, async {
        loop {
            let partial = std::fs::read_dir(store)
                .unwrap()
                .filter(|entry| {
                    entry
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "part")
                })
                .count();
            if partial == slots {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();

    // This body is larger than the connection window. The other requests still hold every slot.
    let extra = timeout(WAIT, post().body(vec![7u8; 3 << 20]).send())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(extra.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(
        extra
            .text()
            .await
            .unwrap()
            .contains("téléversements en cours")
    );
    assert_eq!(
        machine.get("/", Some(cookie)).await.status(),
        StatusCode::OK
    );

    release.send(true).unwrap();
    timeout(WAIT, async {
        while let Some(response) = uploads.join_next().await {
            assert_eq!(response.unwrap().unwrap().status(), StatusCode::CREATED);
        }
    })
    .await
    .unwrap();
}

/// The chat's WebSocket on `host`, from a page of `origin`.
async fn chat_on(
    address: SocketAddr,
    host: &str,
    origin: &str,
    cookie: &str,
) -> Result<Socket, tungstenite::Error> {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("host", host.parse().unwrap());
    headers.insert("origin", origin.parse().unwrap());
    headers.insert("cookie", cookie.parse().unwrap());
    timeout(WAIT, tokio_tungstenite::connect_async(request))
        .await
        .unwrap()
        .map(|(socket, _)| socket)
}

/// Opens the machine `id` as its button does: the host of its origin, and the path that
/// exchanges the token.
async fn open(address: SocketAddr, id: &str, session: &str, action: &str) -> (String, String) {
    let answer = json(
        post(
            address,
            &format!("/auth/machines/{id}/{action}"),
            "",
            session,
        )
        .await,
    )
    .await;
    let url = url::Url::parse(answer["url"].as_str().unwrap()).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.port(), Some(address.port()));
    let host = format!("{}:{}", url.host_str().unwrap(), address.port());
    assert_eq!(host, format!("{id}.localhost:{}", address.port()));
    let path = format!("{}?{}", url.path(), url.query().unwrap());
    (host, path)
}

/// The cookies of the origin of a machine, from the answer that exchanged a token.
fn machine_cookies(entered: &reqwest::Response, destination: &str) -> String {
    assert_eq!(entered.headers()[LOCATION], destination);
    let session = entered
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .map(|value| value.to_str().unwrap())
        .find(|value| value.starts_with("fronde_peer_session="))
        .unwrap();
    assert!(session.contains("; HttpOnly") && session.contains("; SameSite=Lax"));
    assert!(!session.contains("Domain"), "{session}");
    [
        "fronde_peer_session",
        "fronde_peer_name",
        "fronde_peer_origin",
    ]
    .map(|name| set_cookie(entered, name))
    .join("; ")
}

async fn closed_to_sign_in(socket: &mut Socket) {
    match timeout(WAIT, socket.next()).await.unwrap() {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(u16::from(frame.code), CLOSE_SIGNED_OUT)
        }
        other => panic!("expected a close frame, got {other:?}"),
    }
}

async fn hello(socket: &mut Socket) -> (Option<String>, bool, String) {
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
            user,
            no_sign_in,
            log_id,
            ..
        } => (user, no_sign_in, log_id),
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
    // A legacy interface still opens normally, but never as a fresh conversation.
    let refused = post(address, &format!("/auth/machines/{id}/new"), "", &session).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert_eq!(list["peers"][0]["can_start"], false);
    let laptop_session = sign_in(laptop.address).await;
    let list = machines_when(laptop.address, &laptop_session, |list| {
        list["links"][0]["active"] == format!("http://{address}")
    })
    .await;
    assert_eq!(list["links"][0]["name"], "desktop");
    assert_eq!(list["links"][0]["routes"].as_array().unwrap().len(), 2);

    // Only a page of this node at a loopback address opens a machine.
    let open_path = format!("/auth/machines/{id}/open");
    let elsewhere = Origin {
        address,
        host: "desktop.example",
    };
    let refused = elsewhere.post(&open_path, &session).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let listed = json(elsewhere.get("/auth/machines", Some(&session)).await).await;
    assert_eq!(listed["can_open"], false);
    let refused = client()
        .post(format!("http://{address}{open_path}"))
        .header(COOKIE, &session)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    let (host, enter) = open(address, &id, &session, "open").await;
    let machine = Origin {
        address,
        host: &host,
    };
    // The sign-in of this node opens nothing there, and none of this node's own is reached.
    for path in [
        "/",
        "/auth/machines",
        "/auth/services",
        "/auth/settings",
        "/auth/browser",
        "/auth/browser/setup",
        "/auth/browser/fronde.xpi",
        "/ws/files/1/changes",
        "/ws/files/1/changes/1",
        "/mcp",
        "/node/ws",
    ] {
        let closed = machine.get(path, Some(&session)).await;
        assert_eq!(closed.status(), StatusCode::FORBIDDEN, "{path}");
        assert!(closed.text().await.unwrap().contains("Machine fermée"));
    }
    for path in [
        "/auth/machines/code",
        "/auth/sign-in",
        "/auth/settings/accounts",
        "/auth/settings/password",
        "/auth/browser/pair",
        "/node/pair",
    ] {
        let closed = machine.post(path, &session).await;
        assert_eq!(closed.status(), StatusCode::FORBIDDEN, "{path}");
        assert!(closed.text().await.unwrap().contains("Machine fermée"));
    }
    let mut socket = chat_on(address, &host, &format!("http://{host}"), &session)
        .await
        .unwrap();
    closed_to_sign_in(&mut socket).await;

    // The token becomes the cookie of that origin, once.
    let entered = machine.get(&enter, None).await;
    assert_eq!(entered.status(), StatusCode::SEE_OTHER);
    let cookies = machine_cookies(&entered, "/");
    assert!(cookies.contains("fronde_peer_name=laptop"), "{cookies}");
    let again = machine.get(&enter, None).await;
    assert_eq!(again.status(), StatusCode::FORBIDDEN);
    assert!(!again.headers().contains_key(SET_COOKIE));

    let page = machine.get("/", Some(&cookies)).await;
    assert_eq!(page.text().await.unwrap(), LAPTOP);
    // The cookie of the machine is not this node's sign-in, under any name.
    let value = cookies.split([';', '=']).nth(1).unwrap();
    for cookie in [cookies.clone(), format!("fronde_session={value}")] {
        let page = get(address, "/", Some(&cookie)).await;
        assert_eq!(page.headers()[LOCATION], "/sign-in", "{cookie}");
    }
    // The laptop's own machines, with no relay beyond it.
    let relayed = json(machine.get("/auth/machines", Some(&cookies)).await).await;
    assert_eq!(relayed["can_open"], false);
    assert_eq!(relayed["links"][0]["name"], "desktop");
    for action in ["open", "new"] {
        let chained = machine
            .post(&format!("/auth/machines/{id}/{action}"), &cookies)
            .await;
        assert_eq!(chained.status(), StatusCode::FORBIDDEN);
    }
    // The settings there are the laptop's: no sign-in, so no password to change.
    let settings = json(machine.get("/auth/settings", Some(&cookies)).await).await;
    assert_eq!(settings["password"]["change"], false);
    let settings = json(get(address, "/auth/settings", Some(&session)).await).await;
    assert_eq!(settings["password"]["change"], true);
    // No service worker installs through a relay, whatever its path.
    let worker = client()
        .get(format!("http://{address}/sw.js"))
        .header(HOST, &host)
        .header(COOKIE, &cookies)
        .header("service-worker", "script")
        .send()
        .await
        .unwrap();
    assert_eq!(worker.status(), StatusCode::NOT_FOUND);

    // The chat is the laptop's, without its password.
    let mut socket = chat_on(address, &host, &format!("http://{host}"), &cookies)
        .await
        .unwrap();
    let (user, no_sign_in, log_id) = hello(&mut socket).await;
    assert_eq!(user.as_deref(), Some("Laptop"));
    assert!(no_sign_in);
    let changes = machine
        .get(
            &format!("/ws/files/1/changes?log_id={log_id}"),
            Some(&cookies),
        )
        .await;
    assert_eq!(changes.status(), StatusCode::OK);
    assert_eq!(
        changes.json::<Value>().await.unwrap(),
        serde_json::json!({"project":false,"turns":[]})
    );
    let missing = machine
        .get(
            &format!("/ws/files/1/changes/1?log_id={log_id}"),
            Some(&cookies),
        )
        .await;
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    for path in ["/ws/files/1/changes", "/ws/files/1/changes/1"] {
        let wrong = format!("{path}?log_id={}", "a".repeat(32));
        let refused = machine.get(&wrong, Some(&cookies)).await;
        assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{path}");
        assert!(refused.bytes().await.unwrap().is_empty());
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

    // A file goes to the machine and comes back, larger than one HTTP/2 window.
    let bytes = vec![7u8; 3 << 20];
    let uploaded = client()
        .post(format!("http://{address}/ws/attachments?name=big.bin"))
        .header(HOST, &host)
        .header("origin", format!("http://{host}"))
        .header(COOKIE, &cookies)
        .body(bytes.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(uploaded.status(), StatusCode::CREATED);
    let kept: Value = serde_json::from_slice(&uploaded.bytes().await.unwrap()).unwrap();
    let path = format!("/ws/attachments/{}", kept["id"].as_str().unwrap());
    let back = machine.get(&path, Some(&cookies)).await;
    assert_eq!(back.bytes().await.unwrap(), bytes);
    // It is the machine's file, not this node's.
    let local = get(address, &path, Some(&session)).await;
    assert_eq!(local.status(), StatusCode::NOT_FOUND);

    parallel_uploads_share_one_link(
        &machine,
        &cookies,
        &laptop_config.with_file_name("data").join("attachments"),
    )
    .await;

    // The page of one origin opens no socket on the other.
    let local = format!("http://{address}");
    for (host, origin, cookie) in [
        (host.as_str(), local.as_str(), cookies.as_str()),
        (
            &address.to_string(),
            &format!("http://{host}"),
            session.as_str(),
        ),
    ] {
        match chat_on(address, host, origin, cookie).await {
            Err(tungstenite::Error::Http(response)) => {
                assert_eq!(response.status(), StatusCode::FORBIDDEN)
            }
            other => panic!("expected a refusal for {origin} on {host}, got {other:?}"),
        }
    }

    // Signing out on this node ends the sessions of the machines.
    post(address, "/auth/sign-out", "", &session).await;
    chat_closes(&mut socket, WAIT).await;
    let closed = machine.get("/", Some(&cookies)).await;
    assert_eq!(closed.status(), StatusCode::FORBIDDEN);
    let closed = machine.get("/ws/files/1/changes", Some(&cookies)).await;
    assert_eq!(closed.status(), StatusCode::FORBIDDEN);

    // A new password ends them too.
    let (_, enter) = open(address, &id, &session, "open").await;
    let cookies = machine_cookies(&machine.get(&enter, None).await, "/");
    let mut socket = chat_on(address, &host, &format!("http://{host}"), &cookies)
        .await
        .unwrap();
    let (user, no_sign_in, _) = hello(&mut socket).await;
    assert_eq!(user.as_deref(), Some("Laptop"));
    assert!(no_sign_in);
    let new = serde_json::json!({
        "current": PASSWORD,
        "new": "a new password of the owner",
        "again": "a new password of the owner",
    });
    let changed = client()
        .post(format!("http://{address}/auth/settings/password"))
        .header(ORIGIN, format!("http://{address}"))
        .header(CONTENT_TYPE, "application/json")
        .header(COOKIE, &session)
        .body(new.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);
    let session = set_cookie(&changed, "fronde_session");
    chat_closes(&mut socket, WAIT).await;
    let closed = machine.get("/", Some(&cookies)).await;
    assert_eq!(closed.status(), StatusCode::FORBIDDEN);

    // Removing the machine closes it.
    let (_, enter) = open(address, &id, &session, "open").await;
    let cookies = machine_cookies(&machine.get(&enter, None).await, "/");
    let mut socket = chat_on(address, &host, &format!("http://{host}"), &cookies)
        .await
        .unwrap();
    let (user, no_sign_in, _) = hello(&mut socket).await;
    assert_eq!(user.as_deref(), Some("Laptop"));
    assert!(no_sign_in);
    let removed = post(
        address,
        &format!("/auth/machines/{id}/remove"),
        "",
        &session,
    )
    .await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    chat_closes(&mut socket, WAIT).await;
    let closed = machine.get("/", Some(&cookies)).await;
    assert_eq!(closed.status(), StatusCode::FORBIDDEN);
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
    let laptop = start(&laptop_config, NEW_CHAT).await;
    let list = machines_when(address, &session, |list| {
        list["peers"][0]["connected"] == true
    })
    .await;
    assert_eq!(list["peers"][0]["can_start"], true);
    let id = list["peers"][0]["id"].as_str().unwrap().to_owned();
    let (host, enter) = open(address, &id, &session, "new").await;
    let machine = Origin {
        address,
        host: &host,
    };
    let destination = "/new?from=machines";
    let entered = machine.get(&enter, None).await;
    assert_eq!(entered.status(), StatusCode::SEE_OTHER);
    let cookies = machine_cookies(&entered, destination);
    let page = machine.get(destination, Some(&cookies)).await;
    assert_eq!(page.text().await.unwrap(), NEW_CHAT);
    assert_eq!(
        machine.get(&enter, None).await.status(),
        StatusCode::FORBIDDEN
    );

    // The node reads its interface on each request. Replacing it without restarting must
    // never expose a legacy composer that would silently switch to the main conversation.
    let back = format!("href=\"http://{address}/connections\"");
    let index = laptop_config.with_file_name("site").join("index.html");
    let custom = |opening: &str| format!("<!doctype html>\n{opening}\n</html>");
    for html in [
        LAPTOP.to_owned(),
        custom(r#"<html lang="fr" data-fronde-peer-new="2">"#),
        custom(r#"<!-- <html lang="fr" data-fronde-peer-new="1"> --><html>"#),
        custom(r#"<html><body data-fronde-peer-new="1"></body>"#),
        custom(r#"<html lang="fr" data-fronde-peer-new="2" data-fronde-peer-new="1">"#),
        custom(
            r#"<html lang="fr" data-fronde-peer-new="1">
<body DATA-FRONDE-PEER-NEW="1"></body>"#,
        ),
    ] {
        std::fs::write(&index, &html).unwrap();
        let response = machine.get(destination, Some(&cookies)).await;
        assert_eq!(response.status(), StatusCode::CONFLICT, "{html}");
        assert!(!response.headers().contains_key(LOCATION));
        assert!(response.text().await.unwrap().contains(&back));
    }
    std::fs::write(&index, NEW_CHAT).unwrap();
    let (_, pending) = open(address, &id, &session, "new").await;
    laptop.server.abort();
    machines_when(address, &session, |list| {
        list["peers"][0]["connected"] == false
    })
    .await;
    let stale = post(address, &format!("/auth/machines/{id}/new"), "", &session).await;
    assert_eq!(stale.status(), StatusCode::SERVICE_UNAVAILABLE);
    let stale = machine.get(&pending, None).await;
    assert!(!stale.headers().contains_key(LOCATION));
    assert!(!stale.headers().contains_key(SET_COOKIE));
    assert!(stale.text().await.unwrap().contains(&back));
    let page = machine.get(destination, Some(&cookies)).await;
    assert_eq!(page.status(), StatusCode::SERVICE_UNAVAILABLE);
    let page = page.text().await.unwrap();
    assert!(page.contains("laptop est hors ligne"), "{page}");
    assert!(page.contains(&back), "{page}");
    desktop.server.abort();
}

/// With `auth = "none"` no sign-in tells the origins apart: the host does.
#[tokio::test]
async fn without_a_sign_in_the_origin_of_a_machine_still_reaches_nothing_here() {
    let directory = tempfile::tempdir().unwrap();
    let config = prepare(directory.path(), "Desktop");
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace("password = { file = \"password\" }", "auth = \"none\"");
    fronde_hub::private::write(&config, text).unwrap();
    let desktop = start(&config, DESKTOP).await;
    let address = desktop.address;
    let on = |host: String| async move {
        let origin = Origin {
            address,
            host: &host,
        };
        let mut statuses = Vec::new();
        for path in ["/", "/auth/machines"] {
            statuses.push(origin.get(path, None).await.status());
        }
        statuses
    };
    let port = address.port();
    assert_eq!(
        on(format!("localhost:{port}")).await,
        [StatusCode::OK, StatusCode::OK]
    );
    for host in [
        format!("{}.localhost:{port}", uuid::Uuid::new_v4()),
        format!("fronde.localhost:{port}"),
    ] {
        assert_eq!(
            on(host.clone()).await,
            [StatusCode::FORBIDDEN, StatusCode::FORBIDDEN],
            "{host}"
        );
    }
    let host = format!("{}.localhost:{port}", uuid::Uuid::new_v4());
    let mut socket = chat_on(address, &host, &format!("http://{host}"), "a=b")
        .await
        .unwrap();
    closed_to_sign_in(&mut socket).await;
    desktop.server.abort();
}

#[tokio::test]
async fn opening_a_machine_requires_a_password_on_the_accepting_node() {
    let directory = tempfile::tempdir().unwrap();
    let config = prepare(directory.path(), "Desktop");
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace("password = { file = \"password\" }", "auth = \"none\"");
    fronde_hub::private::write(&config, text).unwrap();
    let desktop = start(&config, DESKTOP).await;

    // Reject the request before even looking up a machine; no peer or remote service is needed.
    let id = uuid::Uuid::new_v4();
    for action in ["open", "new"] {
        let path = format!("/auth/machines/{id}/{action}");
        let refused = post(desktop.address, &path, "", "").await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(!refused.headers().contains_key(SET_COOKIE));
    }
    let list = json(get(desktop.address, "/auth/machines", None).await).await;
    assert_eq!(list["can_open"], false);
    assert_eq!(
        get(desktop.address, "/", None).await.status(),
        StatusCode::OK
    );
    desktop.server.abort();
}

#[tokio::test]
async fn a_node_cannot_pair_with_itself() {
    let directory = tempfile::tempdir().unwrap();
    let config = prepare(directory.path(), "Desktop");
    let desktop = start(&config, DESKTOP).await;
    let address = desktop.address;
    let session = sign_in(address).await;
    let code = new_code(address, &session).await;
    let pair = |node_id: String, code: String| async move {
        let body = serde_json::json!({
            "code": code,
            "node_id": node_id,
            "name": "desktop",
            "platform": "linux",
        });
        client()
            .post(format!("http://{address}/node/pair"))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap()
    };
    // The node makes its identifier at its first pairing request.
    let other = uuid::Uuid::new_v4().to_string();
    let wrong = pair(other.clone(), "AAAA-AAAA-AAAA".into()).await;
    assert_eq!(wrong.status(), StatusCode::FORBIDDEN);
    let database = fronde_db::open(&config.with_file_name("data"))
        .await
        .unwrap();
    let own = fronde_db::kv::get(&database, "central", "node_id")
        .await
        .unwrap()
        .unwrap();
    let refused = pair(String::from_utf8(own).unwrap(), code.clone()).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let why = refused.text().await.unwrap();
    assert!(why.contains("cannot pair with itself"), "{why}");
    // The code is not used up.
    assert_eq!(pair(other, code).await.status(), StatusCode::OK);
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
        "[links.maison]\nroutes = [\"https://maison.example\"]\ntoken = { stored = \"maison\" }\n",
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
    fronde::link::add_route(&path, "maison", "http://127.0.0.1:8485", &mut out).unwrap();
    assert_eq!(
        routes(),
        ["https://maison.example/", "http://127.0.0.1:8485/"]
    );
    for refused in [
        fronde::link::add_route(&path, "maison", "http://127.0.0.1:8485", &mut out),
        fronde::link::add_route(&path, "maison", "http://192.168.1.10:8484", &mut out),
        fronde::link::add_route(&path, "other", "https://other.example", &mut out),
        fronde::link::remove_route(&path, "maison", "https://other.example", &mut out),
    ] {
        assert!(refused.is_err());
    }
    fronde::link::remove_route(&path, "maison", "https://maison.example", &mut out).unwrap();
    assert_eq!(routes(), ["http://127.0.0.1:8485/"]);
    let error =
        fronde::link::remove_route(&path, "maison", "http://127.0.0.1:8485", &mut out).unwrap_err();
    assert!(error.to_string().contains("only route"), "{error}");

    // `[central]` has one address, bound to its token.
    let central =
        "[central]\nurl = \"https://central.example\"\ntoken = { stored = \"central\" }\n";
    let path = prepare(directory.path(), "Desktop");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(central);
    fronde_hub::private::write(&path, &text).unwrap();
    let error =
        fronde::link::add_route(&path, "central", "https://other.example", &mut out).unwrap_err();
    assert!(error.to_string().contains("link again"), "{error}");
    assert!(std::fs::read_to_string(&path).unwrap().contains(central));
}

/// The stored token of a link is sent only for the link it was stored for.
#[tokio::test]
async fn a_node_does_not_start_with_the_token_of_another_link() {
    let directory = tempfile::tempdir().unwrap();
    let path = prepare(directory.path(), "Laptop");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(
        "[links.maison]\nroutes = [\"https://maison.example\"]\ntoken = { stored = \"maison\" }\n",
    );
    fronde_hub::private::write(&path, &text).unwrap();
    let config = fronde_hub::config::load(&path).unwrap();
    fronde_hub::private::prepare_data_dir(&config.data.dir).unwrap();
    let database = fronde_db::open(&config.data.dir).await.unwrap();
    fronde_db::secrets::store(
        &database,
        &config.master_key_backends().unwrap(),
        "central",
        "maison",
        "link:desktop",
        &"a node token".to_owned().into(),
    )
    .await
    .unwrap();
    database.close().await.unwrap();
    let site = site(path.parent().unwrap(), LAPTOP);
    let error = timeout(WAIT, fronde::start_with(config, fake_connector(), &site))
        .await
        .unwrap()
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("is for link:desktop, not link:maison"),
        "{error:#}"
    );
}
