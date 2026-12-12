//! The central alone: sign-in, pairing, the node endpoint and the pages. The relay to a real
//! node is tested in `crates/server/tests/central.rs`.

use fronde_central::{nodes, people};
use fronde_entity::central::pairing_codes;
use fronde_protocol::node::{NODE_PROTOCOL, NODE_PROTOCOL_HEADER, PairRequest};
use futures::StreamExt as _;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_TYPE, COOKIE, LOCATION, ORIGIN, SET_COOKIE};
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{self, client::IntoClientRequest as _};

const WAIT: Duration = Duration::from_secs(10);

struct Running {
    address: SocketAddr,
    db: fronde_central::DatabaseConnection,
    directory: tempfile::TempDir,
}

async fn start() -> Running {
    let directory = tempfile::tempdir().unwrap();
    let config = config(directory.path());
    let (address, _) = fronde_central::start(config.clone()).await.unwrap();
    let db = fronde_central::open(&config.data.dir).await.unwrap();
    Running {
        address,
        db,
        directory,
    }
}

fn config(directory: &Path) -> fronde_central::config::Config {
    toml::from_str(&format!(
        "[server]\nlisten = \"127.0.0.1:0\"\n\n[data]\ndir = {:?}\n",
        directory.join("data").display().to_string()
    ))
    .unwrap()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Posts the form `body` to `path`, as a page of the central does.
async fn post(
    address: SocketAddr,
    path: &str,
    body: &str,
    cookie: Option<&str>,
) -> reqwest::Response {
    let mut request = client()
        .post(format!("http://{address}{path}"))
        .header(ORIGIN, format!("http://{address}"))
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(body.to_owned());
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    timeout(WAIT, request.send()).await.unwrap().unwrap()
}

async fn get(address: SocketAddr, path: &str, cookie: Option<&str>) -> reqwest::Response {
    let mut request = client().get(format!("http://{address}{path}"));
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    timeout(WAIT, request.send()).await.unwrap().unwrap()
}

fn location(response: &reqwest::Response) -> &str {
    response.headers()[LOCATION].to_str().unwrap()
}

/// The `name=value` of the requested cookie a response sets.
fn set_cookie(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().unwrap().split(';').next())
        .find(|pair| pair.split_once('=').is_some_and(|(key, _)| key == name))
        .map(str::to_owned)
}

async fn sign_in(address: SocketAddr, name: &str, password: &str) -> String {
    let response = post(
        address,
        "/central/sign-in",
        &format!("name={name}&password={password}"),
        None,
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&response), "/");
    set_cookie(&response, "fronde_central").unwrap()
}

async fn pair(address: SocketAddr, code: &str, node_id: &str) -> reqwest::Response {
    let body = serde_json::json!({
        "code": code,
        "node_id": node_id,
        "name": "laptop",
        "platform": "linux",
    });
    timeout(
        WAIT,
        client()
            .post(format!("http://{address}/node/pair"))
            .header(CONTENT_TYPE, "application/json")
            .body(body.to_string())
            .send(),
    )
    .await
    .unwrap()
    .unwrap()
}

fn node_request(
    address: SocketAddr,
    token: &str,
    version: Option<u32>,
) -> tungstenite::handshake::client::Request {
    let mut request = format!("ws://{address}/node/ws")
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    if let Some(version) = version {
        request
            .headers_mut()
            .insert(NODE_PROTOCOL_HEADER, version.into());
    }
    request
}

/// Opens `GET /node/ws` with `token` and `version`; the status of the answer.
async fn connect(address: SocketAddr, token: &str, version: Option<u32>) -> (u16, String) {
    let request = node_request(address, token, version);
    match timeout(WAIT, tokio_tungstenite::connect_async(request))
        .await
        .unwrap()
    {
        Ok((_, response)) => (response.status().as_u16(), String::new()),
        Err(tungstenite::Error::Http(response)) => (
            response.status().as_u16(),
            String::from_utf8_lossy(response.body().as_deref().unwrap_or_default()).into_owned(),
        ),
        Err(error) => panic!("{error}"),
    }
}

#[tokio::test]
async fn listening_outside_loopback_requires_secure_cookies() {
    let directory = tempfile::tempdir().unwrap();
    let mut config = config(directory.path());
    config.server.listen = "0.0.0.0:0".parse().unwrap();
    let error = fronde_central::start(config).await.unwrap_err();
    assert!(error.to_string().contains("secure_cookie = true"));
    assert!(error.to_string().contains("HTTPS"));
}

#[tokio::test]
async fn a_person_signs_in_with_their_name_and_password() {
    let central = start().await;
    let password = fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();

    let response = get(central.address, "/", None).await;
    assert_eq!(location(&response), "/central/sign-in");
    let response = get(central.address, "/central/", None).await;
    assert_eq!(location(&response), "/central/sign-in");

    let wrong = post(
        central.address,
        "/central/sign-in",
        "name=maman&password=wrong",
        None,
    )
    .await;
    assert_eq!(location(&wrong), "/central/sign-in?error=1");
    assert!(wrong.headers().get(SET_COOKIE).is_none());
    let nobody = post(
        central.address,
        "/central/sign-in",
        &format!("name=papa&password={}", *password),
        None,
    )
    .await;
    assert_eq!(location(&nobody), "/central/sign-in?error=1");

    let cookie = sign_in(central.address, "maman", &password).await;
    let home = get(central.address, "/central/", Some(&cookie)).await;
    assert_eq!(home.status(), StatusCode::OK);
    let page = home.text().await.unwrap();
    assert!(page.contains("Bonjour maman"), "{page}");
    assert!(page.contains("Aucune machine"), "{page}");
    // No node yet: the person's page.
    let response = get(central.address, "/", Some(&cookie)).await;
    assert_eq!(location(&response), "/central/");

    // A new password signs every browser out.
    fronde_central::people::reset(&central.db, "maman")
        .await
        .unwrap();
    let response = get(central.address, "/central/", Some(&cookie)).await;
    assert_eq!(location(&response), "/central/sign-in");
}

/// With a service worker, the browser would answer `/` and `/sign-in` itself and would not get
/// the central's redirects.
#[tokio::test]
async fn the_central_refuses_the_service_worker_of_a_node() {
    let central = start().await;
    for path in [
        "/sw.js",
        "/sw.js?x=1",
        "/%73w.js",
        "/%73%77%2E%6A%73",
        "/SW.js",
        "//sw.js",
        "/%2Fsw.js",
        "/sw.js/",
    ] {
        let response = get(central.address, path, None).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
    }
    let response = get(central.address, "/central", None).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
}

#[tokio::test]
async fn a_form_from_another_site_is_refused() {
    let central = start().await;
    let password = fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();
    let response = timeout(
        WAIT,
        client()
            .post(format!("http://{}/central/sign-in", central.address))
            .header(ORIGIN, "http://evil.example")
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(format!("name=maman&password={}", *password))
            .send(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_person_changes_their_password() {
    let central = start().await;
    let password = fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();
    let cookie = sign_in(central.address, "maman", &password).await;

    let short = post(
        central.address,
        "/central/password",
        &format!("current={}&new=short&again=short", *password),
        Some(&cookie),
    )
    .await;
    assert!(short.text().await.unwrap().contains("au moins"));

    let changed = post(
        central.address,
        "/central/password",
        &format!(
            "current={}&new=le+nouveau+secret&again=le+nouveau+secret",
            *password
        ),
        Some(&cookie),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::OK);
    let new_cookie = set_cookie(&changed, "fronde_central").unwrap();
    assert!(
        changed
            .text()
            .await
            .unwrap()
            .contains("Mot de passe changé")
    );
    // The old cookie is signed out; the one the answer set works.
    let response = get(central.address, "/central/", Some(&cookie)).await;
    assert_eq!(location(&response), "/central/sign-in");
    let response = get(central.address, "/central/", Some(&new_cookie)).await;
    assert_eq!(response.status(), StatusCode::OK);
    sign_in(central.address, "maman", "le+nouveau+secret").await;
}

#[tokio::test]
async fn a_code_pairs_one_node_once() {
    let central = start().await;
    fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();
    let node_id = "6f9619ff-8b86-4011-b42d-00c04fc964ff";

    let response = pair(central.address, "AAAA-BBBB-CCCC", node_id).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("wrong, used or expired")
    );

    let code = fronde_central::nodes::new_code(&central.db, "maman")
        .await
        .unwrap();
    // Typed in lowercase, as a person may.
    let response = pair(central.address, &code.to_lowercase(), node_id).await;
    assert_eq!(response.status(), StatusCode::OK);
    let answer: serde_json::Value =
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let token = answer["token"].as_str().unwrap().to_owned();
    assert_eq!(token.len(), 64);
    let again = pair(central.address, &code, node_id).await;
    assert_eq!(again.status(), StatusCode::FORBIDDEN);

    let nodes = fronde_central::nodes::of(&central.db, "maman")
        .await
        .unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "laptop");
    assert_ne!(nodes[0].token_digest, token, "only the digest is kept");

    // Pairing again with the owner's code gives a new token; the old one stops working.
    let code = fronde_central::nodes::new_code(&central.db, "maman")
        .await
        .unwrap();
    let response = pair(central.address, &code, node_id).await;
    let answer: serde_json::Value =
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let new_token = answer["token"].as_str().unwrap();
    assert_ne!(new_token, token);
    assert_eq!(
        connect(central.address, &token, Some(NODE_PROTOCOL))
            .await
            .0,
        401
    );
}

#[tokio::test]
async fn a_node_connects_with_its_token_and_version() {
    let central = start().await;
    fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();
    let code = fronde_central::nodes::new_code(&central.db, "maman")
        .await
        .unwrap();
    let response = pair(
        central.address,
        &code,
        "6f9619ff-8b86-4011-b42d-00c04fc964ff",
    )
    .await;
    let answer: serde_json::Value =
        serde_json::from_slice(&response.bytes().await.unwrap()).unwrap();
    let token = answer["token"].as_str().unwrap();

    let (status, refusal) = connect(central.address, token, Some(NODE_PROTOCOL + 1)).await;
    assert_eq!(status, 400);
    assert!(
        refusal.contains(&format!("protocol {NODE_PROTOCOL}"))
            && refusal.contains(&(NODE_PROTOCOL + 1).to_string()),
        "{refusal}"
    );
    let (status, refusal) = connect(central.address, token, None).await;
    assert_eq!(status, 400);
    assert!(refusal.contains("none"), "{refusal}");
    let (status, refusal) = connect(central.address, "not a token", Some(NODE_PROTOCOL)).await;
    assert_eq!(status, 401);
    assert!(refusal.contains("fronde link"), "{refusal}");
    assert_eq!(
        connect(central.address, token, Some(NODE_PROTOCOL)).await.0,
        101
    );
}

#[tokio::test]
async fn an_offline_node_is_refused_at_once() {
    let central = start().await;
    let password = fronde_central::people::add(&central.db, "maman")
        .await
        .unwrap();
    let cookie = sign_in(central.address, "maman", &password).await;
    let page = post(central.address, "/central/pair", "", Some(&cookie)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let page = page.text().await.unwrap();
    let code = page
        .split_once("<p class=\"code\">")
        .and_then(|(_, tail)| tail.split_once("</p>"))
        .unwrap()
        .0;
    let node_id = "6f9619ff-8b86-4011-b42d-00c04fc964ff";
    assert_eq!(
        pair(central.address, code, node_id).await.status(),
        StatusCode::OK
    );

    let password = fronde_central::people::add(&central.db, "papa")
        .await
        .unwrap();
    let other_cookie = sign_in(central.address, "papa", &password).await;
    // A previous person's selection is not a request for this person's only node.
    let other_node = new_pair_request(&central, "papa").await;
    nodes::pair(&central.db, &other_node)
        .await
        .unwrap()
        .unwrap();
    let other_cookie = format!("{other_cookie}; fronde_node={node_id}");
    let other = get(central.address, "/t/2", Some(&other_cookie)).await;
    assert_eq!(other.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&other), "/central/");

    let response = get(central.address, "/t/2", Some(&cookie)).await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("laptop est hors ligne")
    );
    let home = get(central.address, "/central/", Some(&cookie)).await;
    assert!(home.text().await.unwrap().contains("jamais connectée"));
}

/// Pairing data for a node that has not connected before.
async fn new_pair_request(central: &Running, owner: &str) -> PairRequest {
    PairRequest {
        code: nodes::new_code(&central.db, owner).await.unwrap(),
        node_id: uuid::Uuid::new_v4().to_string(),
        name: "laptop".into(),
        platform: "linux".into(),
    }
}

#[tokio::test]
async fn a_removed_selection_requires_an_explicit_choice_before_relay() {
    let central = start().await;
    let address = central.address;
    let password = people::add(&central.db, "maman").await.unwrap();
    let cookie = sign_in(address, "maman", &password).await;
    let first = new_pair_request(&central, "maman").await;
    nodes::pair(&central.db, &first).await.unwrap().unwrap();
    let other = new_pair_request(&central, "maman").await;
    nodes::pair(&central.db, &other).await.unwrap().unwrap();

    let form = format!("node={}", first.node_id);
    let opened = post(address, "/central/open", &form, Some(&cookie)).await;
    let stale = format!("{cookie}; {}", set_cookie(&opened, "fronde_node").unwrap());
    let removed = post(address, "/central/remove", &form, Some(&stale)).await;
    assert_eq!(location(&removed), "/central/");
    assert!(set_cookie(&removed, "fronde_node").is_none());

    // An open tab may still send an attachment or try to reconnect. The other node
    // is offline: even reaching its connection check would give 503, not the picker.
    let upload = post(
        address,
        "/ws/attachments?name=note.txt",
        "note",
        Some(&stale),
    )
    .await;
    assert_eq!(upload.status(), StatusCode::SEE_OTHER);
    assert_eq!(location(&upload), "/central/");
    assert!(set_cookie(&upload, "fronde_node").is_none());

    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    request.headers_mut().insert(COOKIE, stale.parse().unwrap());
    request
        .headers_mut()
        .insert(ORIGIN, format!("http://{address}").parse().unwrap());
    let result = timeout(WAIT, tokio_tungstenite::connect_async(request))
        .await
        .unwrap();
    let Err(tungstenite::Error::Http(response)) = result else {
        panic!("expected a redirect to the picker");
    };
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[LOCATION], "/central/");

    let picker = get(address, "/central/", Some(&stale)).await;
    assert_eq!(picker.status(), StatusCode::OK);
    assert!(set_cookie(&picker, "fronde_node").is_none());
    assert!(!picker.text().await.unwrap().contains("affichée ici"));
    let form = format!("node={}", other.node_id);
    let opened = post(address, "/central/open", &form, Some(&stale)).await;
    assert_eq!(location(&opened), "/");
    let selected = format!("{cookie}; {}", set_cookie(&opened, "fronde_node").unwrap());
    let page = get(address, "/", Some(&selected)).await;
    assert_eq!(page.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn another_person_cannot_take_a_paired_node() {
    let central = start().await;
    people::add(&central.db, "maman").await.unwrap();
    people::add(&central.db, "papa").await.unwrap();
    let request = new_pair_request(&central, "maman").await;
    let original = nodes::pair(&central.db, &request).await.unwrap().unwrap();

    let mut other = new_pair_request(&central, "papa").await;
    other.node_id.clone_from(&request.node_id);
    assert!(matches!(
        nodes::pair(&central.db, &other).await.unwrap(),
        Err(nodes::Refusal::OtherOwner)
    ));
    assert!(matches!(
        nodes::pair(&central.db, &other).await.unwrap(),
        Err(nodes::Refusal::Code)
    ));
    let node = nodes::by_token(&central.db, &original.token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(node.owner, "maman");
}

#[tokio::test]
async fn an_expired_pairing_code_is_refused() {
    let central = start().await;
    people::add(&central.db, "maman").await.unwrap();
    let request = new_pair_request(&central, "maman").await;
    let code = pairing_codes::Entity::find()
        .one(&central.db)
        .await
        .unwrap()
        .unwrap();
    let mut code: pairing_codes::ActiveModel = code.into();
    code.expires_at = Set(chrono::Utc::now() - Duration::from_secs(60));
    code.update(&central.db).await.unwrap();

    let response = pair(central.address, &request.code, &request.node_id).await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(nodes::of(&central.db, "maman").await.unwrap().is_empty());
}

#[tokio::test]
async fn removing_a_connected_node_closes_its_connection() {
    let central = start().await;
    let password = people::add(&central.db, "maman").await.unwrap();
    let cookie = sign_in(central.address, "maman", &password).await;
    let request = new_pair_request(&central, "maman").await;
    let paired = nodes::pair(&central.db, &request).await.unwrap().unwrap();
    let connection = node_request(central.address, &paired.token, Some(NODE_PROTOCOL));
    let (mut socket, _) = timeout(WAIT, tokio_tungstenite::connect_async(connection))
        .await
        .unwrap()
        .unwrap();
    timeout(WAIT, async {
        while nodes::by_token(&central.db, &paired.token)
            .await
            .unwrap()
            .unwrap()
            .last_seen
            .is_none()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the central registers the connected node");

    let response = post(
        central.address,
        "/central/remove",
        &format!("node={}", request.node_id),
        Some(&cookie),
    )
    .await;
    assert_eq!(location(&response), "/central/");
    timeout(WAIT, async {
        while let Some(message) = socket.next().await {
            match message {
                Ok(tungstenite::Message::Close(_))
                | Err(tungstenite::Error::Protocol(
                    tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                )) => break,
                Ok(_) => {}
                Err(error) => panic!("unexpected WebSocket error: {error}"),
            }
        }
    })
    .await
    .expect("the central closes the removed node's socket");
    assert_eq!(
        connect(central.address, &paired.token, Some(NODE_PROTOCOL))
            .await
            .0,
        401
    );
}

#[tokio::test]
async fn the_person_remove_command_deletes_their_nodes_and_codes() {
    let central = start().await;
    people::add(&central.db, "maman").await.unwrap();
    let request = new_pair_request(&central, "maman").await;
    let paired = nodes::pair(&central.db, &request).await.unwrap().unwrap();
    let outstanding = new_pair_request(&central, "maman").await;

    let path = central.directory.path().join("central.toml");
    std::fs::write(
        &path,
        "[server]\nlisten = \"127.0.0.1:0\"\n[data]\ndir = \"data\"\n",
    )
    .unwrap();
    let output = timeout(
        WAIT,
        tokio::process::Command::new(env!("CARGO_BIN_EXE_fronde-central"))
            .args(["person", "remove", "maman", "--config"])
            .arg(path)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(people::find(&central.db, "maman").await.unwrap().is_none());
    assert!(
        nodes::by_token(&central.db, &paired.token)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        nodes::pair(&central.db, &outstanding).await.unwrap(),
        Err(nodes::Refusal::Code)
    ));
}

#[tokio::test]
async fn a_shared_origin_never_relays_an_oidc_callback() {
    let central = start().await;
    let callback = "/central/oidc/callback?state=unused&code=unused";
    let response = get(central.address, callback, None).await;
    assert_eq!(response.status(), 404);
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(
        post(central.address, "/central/oidc/start", "", None)
            .await
            .status(),
        404
    );
}
