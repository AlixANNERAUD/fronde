//! What the tests of the links share: node configurations, a fake agent, an interface with a
//! page of its own, and a browser's requests.

use fronde_agent::acp::{AgentClient, AgentSpec};
use fronde_agent::assistant::Connector;
use fronde_agent::fake::{FakeScript, fake_agent, text_chunk};
use fronde_protocol::{ClientMsg, ServerMsg};
use futures::{SinkExt, StreamExt};
use reqwest::header::{CONTENT_TYPE, COOKIE, ORIGIN};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub const TOKEN: &str = "0123456789abcdef0123456789abcdef";
pub const WAIT: Duration = Duration::from_secs(20);

pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The password of every node of these tests.
pub const PASSWORD: &str = "the node's own password";

/// A node configuration with a password of its own, in `dir/fronde.toml`.
pub fn write_config(dir: &Path, user: &str) -> PathBuf {
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(dir.join("password"), PASSWORD).unwrap();
    let toml = format!(
        "[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = \"token\" }}\n[data]\ndir = \"data\"\ntimezone = \"Europe/Paris\"\nuser = \"{user}\"\n[memory]\ngit = false\n[secrets]\nmaster_key = {{ file = \"master.key\" }}\n[agent]\nenv = {{ FRONDE_TEST = \"1\" }}\n[web]\npassword = {{ file = \"password\" }}\n"
    );
    let path = dir.join("fronde.toml");
    fronde_hub::private::write(&path, toml).unwrap();
    path
}

pub fn fake_connector() -> Connector {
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

/// A built interface in `dir/site` whose page is `index`.
pub fn site(dir: &Path, index: &str) -> PathBuf {
    let site = dir.join("site");
    std::fs::create_dir_all(site.join("assets")).unwrap();
    std::fs::write(site.join("index.html"), index).unwrap();
    std::fs::write(site.join("sw.js"), "// worker").unwrap();
    site
}

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

pub async fn get(address: SocketAddr, path: &str, cookie: Option<&str>) -> reqwest::Response {
    let mut request = client().get(format!("http://{address}{path}"));
    if let Some(cookie) = cookie {
        request = request.header(COOKIE, cookie);
    }
    timeout(WAIT, request.send()).await.unwrap().unwrap()
}

/// Posts the form `body` to `path`, as a page of the server does.
pub async fn post(address: SocketAddr, path: &str, body: &str, cookie: &str) -> reqwest::Response {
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

pub async fn open_chat(address: SocketAddr, cookie: Option<&str>) -> Socket {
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

pub async fn say(socket: &mut Socket, message: ClientMsg) {
    let json = serde_json::to_string(&message).unwrap();
    timeout(WAIT, socket.send(Message::text(json)))
        .await
        .unwrap()
        .unwrap();
}

pub async fn next_message(socket: &mut Socket) -> ServerMsg {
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

pub async fn chat_closes(socket: &mut Socket, wait: Duration) {
    timeout(wait, async {
        while let Some(Ok(message)) = socket.next().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
    })
    .await
    .expect("the browser socket closes");
}
