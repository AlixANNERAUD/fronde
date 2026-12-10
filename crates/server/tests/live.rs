//! A chat with the real Claude adapter, signed in with the owner's subscription. Ignored by
//! default; run it after `mise run agent`, with the adapter's path (`agent/node_modules/.bin`):
//!
//! ```sh
//! FRONDE_LIVE_AGENT=$(which claude-agent-acp) \
//!   mise exec -- cargo nextest run -p fronde --test live --run-ignored only --no-capture
//! ```
//!
//! `FRONDE_LIVE_CLAUDE` optionally names the Claude Code to run instead of the adapter's own.
//!
//! The agent runs through `fronde __confine` with a fresh home in the test's data directory, so it
//! signs in with the token `claude setup-token` prints, in `CLAUDE_CODE_OAUTH_TOKEN`, which the
//! configuration names as `[agent] oauth_token`.

use fronde_protocol::{Card, ChoiceAnswer, ClientMsg, Entry, Event, Field, Response, ServerMsg};
use futures::{SinkExt, StreamExt};
use reqwest::header::{CONTENT_TYPE, SET_COOKIE};
use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";
const PASSWORD: &str = "live";
const TURN: Duration = Duration::from_secs(180);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn config(dir: &Path, agent: &str) -> fronde_hub::config::Config {
    // RUST_LOG shows why an agent failed to start, which the chat only calls an error.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    fronde_hub::private::write(dir.join("token"), TOKEN).unwrap();
    fronde_hub::private::write(dir.join("password"), PASSWORD).unwrap();
    let env = match std::env::var("FRONDE_LIVE_CLAUDE") {
        Ok(claude) => format!("{{ CLAUDE_CODE_EXECUTABLE = {claude:?} }}"),
        Err(_) => "{}".to_owned(),
    };
    let toml = format!(
        "[server]\nlisten = \"127.0.0.1:0\"\ntoken = {{ file = {:?} }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\nuser = \"Alix\"\n[memory]\ngit = false\n[secrets]\nmaster_key = {{ file = {:?} }}\n[web]\npassword = {{ file = {:?} }}\n[agent]\ncommand = [{agent:?}]\nenv = {env}\noauth_token = {{ env = \"CLAUDE_CODE_OAUTH_TOKEN\" }}\n",
        dir.join("token").display().to_string(),
        dir.join("data").display().to_string(),
        dir.join("master.key").display().to_string(),
        dir.join("password").display().to_string(),
    );
    toml::from_str(&toml).unwrap()
}

async fn sign_in(addr: SocketAddr) -> String {
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("http://{addr}/auth/sign-in"))
        .header("origin", format!("http://{addr}"))
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!("password={PASSWORD}"))
        .send()
        .await
        .unwrap();
    let cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    cookie.split(';').next().unwrap().to_owned()
}

async fn open_chat(addr: SocketAddr, cookie: &str) -> Socket {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    let headers = request.headers_mut();
    headers.insert("cookie", cookie.parse().unwrap());
    headers.insert("origin", format!("http://{addr}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    say(
        &mut socket,
        ClientMsg::Hello {
            last_seq: 0,
            log_id: None,
            thread: None,
        },
    )
    .await;
    socket
}

async fn say(socket: &mut Socket, message: ClientMsg) {
    let json = serde_json::to_string(&message).unwrap();
    socket.send(Message::text(json)).await.unwrap();
}

/// Sends `text` and returns the entries of its turn, printed as they come. A permission request
/// fails the test: Fronde's tools are allowed up front.
async fn turn(socket: &mut Socket, text: &str) -> Vec<Event> {
    say(
        socket,
        ClientMsg::Send {
            text: text.into(),
            thread: None,
            attachments: Vec::new(),
        },
    )
    .await;
    let mut events = Vec::new();
    let wait = async {
        while let Some(message) = socket.next().await {
            let Message::Text(json) = message.unwrap() else {
                continue;
            };
            let ServerMsg::Entry(Entry { event, .. }) = serde_json::from_str(&json).unwrap() else {
                continue;
            };
            eprintln!("{}", serde_json::to_string(&event).unwrap());
            if let Event::Request {
                card: Card::Permission { title, .. },
                ..
            } = &event
            {
                panic!("the agent asked for a permission: {title}");
            }
            let ended = matches!(event, Event::TurnEnded { .. });
            events.push(event);
            if ended {
                return;
            }
        }
        panic!("the chat closed during the turn");
    };
    timeout(TURN, wait)
        .await
        .unwrap_or_else(|_| panic!("no turn_ended within {TURN:?}"));
    events
}

#[tokio::test]
#[ignore = "talks to the real Claude; set FRONDE_LIVE_AGENT to the adapter's path"]
async fn live_chat_with_claude() {
    let Ok(agent) = std::env::var("FRONDE_LIVE_AGENT") else {
        eprintln!("FRONDE_LIVE_AGENT is not set: skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    let (addr, _server) = fronde::start_with_helper(config(dir.path(), &agent), helper)
        .await
        .unwrap();
    let cookie = sign_in(addr).await;
    let mut socket = open_chat(addr, &cookie).await;

    let hello = turn(&mut socket, "Bonjour ! Réponds en une seule phrase courte.").await;
    assert!(
        hello
            .iter()
            .any(|event| matches!(event, Event::Assistant { .. })),
        "no answer: {hello:?}"
    );

    turn(&mut socket, "Retiens que je préfère le thé au café.").await;
    // A preference fits the core memory or what Fronde knows about the user; either will do.
    let memory = dir.path().join("data/memory");
    let files = ["MEMORY.md", "USER.md"].map(|file| {
        (
            file,
            std::fs::read_to_string(memory.join(file)).unwrap_or_default(),
        )
    });
    for (file, text) in &files {
        eprintln!("{file}: {text:?}");
    }
    assert!(
        files.iter().any(|(_, text)| text.contains("thé")),
        "the preference was not saved: {files:?}"
    );

    let web = turn(
        &mut socket,
        "Cherche sur le web la version stable actuelle de Rust et réponds en une phrase.",
    )
    .await;
    assert!(
        web.iter()
            .any(|event| matches!(event, Event::Tool { title, .. } if is_web(title))),
        "no web tool ran: {web:?}"
    );
    assert!(
        web.iter()
            .any(|event| matches!(event, Event::Assistant { .. })),
        "no answer: {web:?}"
    );

    let listing = turn(
        &mut socket,
        "Exécute la commande `echo fronde-shell-test`, puis donne le résultat.",
    )
    .await;
    // The adapter titles a shell call « Terminal », without the command.
    assert!(
        listing.iter().any(is_shell),
        "no shell tool ran: {listing:?}"
    );
    assert!(
        reply(&listing).contains("fronde-shell-test"),
        "the command's output did not come back: {listing:?}"
    );
}

/// Claude's own `AskUserQuestion` reaches the chat as a form card (the adapter turns it into an
/// ACP elicitation since Fronde advertises forms), never as a permission, and the answer reaches
/// the model. Run as `live_chat_with_claude` is, with `--run-ignored only`.
#[tokio::test]
#[ignore = "talks to the real Claude; set FRONDE_LIVE_AGENT to the adapter's path"]
async fn live_ask_user_question_becomes_a_card() {
    let Ok(agent) = std::env::var("FRONDE_LIVE_AGENT") else {
        eprintln!("FRONDE_LIVE_AGENT is not set: skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    let (addr, _server) = fronde::start_with_helper(config(dir.path(), &agent), helper)
        .await
        .unwrap();
    let cookie = sign_in(addr).await;
    let mut socket = open_chat(addr, &cookie).await;
    say(
        &mut socket,
        ClientMsg::Send {
            text: "Avec ton outil AskUserQuestion (pas user_ask), demande-moi ma couleur préférée                    parmi Rouge et Bleu, puis répète ma réponse en un mot."
                .into(),
            thread: None,
            attachments: Vec::new(),
        },
    )
    .await;
    let mut answered = None;
    let mut reply = String::new();
    let wait = async {
        while let Some(message) = socket.next().await {
            let Message::Text(json) = message.unwrap() else {
                continue;
            };
            let ServerMsg::Entry(Entry { event, .. }) = serde_json::from_str(&json).unwrap() else {
                continue;
            };
            eprintln!("{}", serde_json::to_string(&event).unwrap());
            match &event {
                Event::Request {
                    card: Card::Permission { title, .. },
                    ..
                } => panic!("the agent asked for a permission: {title}"),
                Event::Request {
                    id,
                    card: Card::Form { fields, .. },
                    from: None,
                    ..
                } => {
                    let Some(Field::Choice { key, options, .. }) = fields.first() else {
                        panic!("not a question: {fields:?}");
                    };
                    let label = options.last().unwrap().label.clone();
                    let response = Response::Form {
                        values: [(
                            key.clone(),
                            ChoiceAnswer {
                                selected: vec![label.clone()],
                                ..ChoiceAnswer::default()
                            }
                            .into(),
                        )]
                        .into(),
                    };
                    say(&mut socket, ClientMsg::Answer { id: *id, response }).await;
                    answered = Some(label);
                }
                Event::Assistant { text } => reply.push_str(text),
                Event::TurnEnded { .. } => return,
                _ => {}
            }
        }
        panic!("the chat closed during the turn");
    };
    timeout(TURN, wait)
        .await
        .unwrap_or_else(|_| panic!("no turn_ended within {TURN:?}"));
    let label = answered.expect("AskUserQuestion never reached the chat as a card");
    assert!(
        reply.contains(&label),
        "the answer {label:?} did not reach the model: {reply:?}"
    );
}

/// The adapter's titles for WebSearch (`Search "…"`, `Web search`) and WebFetch (`Fetch …`).
fn is_web(title: &str) -> bool {
    title.starts_with("Search \"") || title == "Web search" || title.starts_with("Fetch")
}

/// The home instructions reach the model, and the agent calls the hub from its shell with the
/// `fronde` client. Run as `live_chat_with_claude` is, with `--run-ignored only`.
#[tokio::test]
#[ignore = "talks to the real Claude; set FRONDE_LIVE_AGENT to the adapter's path"]
async fn live_home_instructions_and_client() {
    let Ok(agent) = std::env::var("FRONDE_LIVE_AGENT") else {
        eprintln!("FRONDE_LIVE_AGENT is not set: skipped");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let memory = dir.path().join("data/memory");
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::write(
        memory.join("USER.md"),
        "Mon fruit préféré est le kumquat.\n",
    )
    .unwrap();
    let helper = Path::new(env!("CARGO_BIN_EXE_fronde"));
    let (addr, _server) = fronde::start_with_helper(config(dir.path(), &agent), helper)
        .await
        .unwrap();
    let cookie = sign_in(addr).await;
    let mut socket = open_chat(addr, &cookie).await;

    let fruit = turn(
        &mut socket,
        "Quel est mon fruit préféré ? Réponds en un mot, sans utiliser d'outil.",
    )
    .await;
    let answer = reply(&fruit);
    assert!(
        answer.to_lowercase().contains("kumquat"),
        "the home instructions did not reach the model: {answer:?}"
    );

    let listing = turn(
        &mut socket,
        "Exécute dans le shell la commande `fronde ls`, puis dis combien de lignes elle affiche.",
    )
    .await;
    assert!(
        listing.iter().any(is_shell),
        "no shell call of the client: {listing:?}"
    );
    // `fronde ls` prints one line per tool: the answer gives a count, not an error.
    let answer = reply(&listing);
    assert!(
        answer.chars().any(|character| character.is_ascii_digit()),
        "the client gave no listing: {answer:?}"
    );
}

fn is_shell(event: &Event) -> bool {
    matches!(event, Event::Tool { title, .. } if title == "Terminal")
}

/// The assistant's text in `events`, its chunks joined.
fn reply(events: &[Event]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Assistant { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}
