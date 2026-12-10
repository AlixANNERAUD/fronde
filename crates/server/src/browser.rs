//! Connections initiated by paired browser extensions.

mod admin;
mod cookies;
mod package;
mod setup;
mod tools;

#[cfg(test)]
mod tests;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use fronde_db::{DatabaseConnection, browser_devices};
use fronde_hub::origin::Origin;
use secrecy::{ExposeSecret as _, SecretString};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use subtle::ConstantTimeEq as _;
use tokio::sync::{Mutex as AsyncMutex, mpsc, oneshot, watch};
use tokio::time::{Instant, timeout};

pub(super) use admin::routes as admin_routes;
pub(super) use cookies::imported_header;
pub(super) use tools::Cards;

pub(super) const BODY_LIMIT: usize = 8 * 1024 * 1024;
const PROTOCOL_VERSION: u32 = 3;
const FRAME_LIMIT: usize = 16 * 1024 * 1024;
const CODE_LIFETIME: Duration = Duration::from_secs(600);
const KEEPALIVE: Duration = Duration::from_secs(60);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) const DISCONNECTED: &str =
    "Open the paired browser and check the Fronde extension, then retry.";
pub(super) const WRITE_OUTCOME_UNKNOWN: &str =
    "The site may have applied this write. Check it before you send it again";

pub(super) struct Browser {
    database: DatabaseConnection,
    state: AsyncMutex<StateData>,
    /// What [`Browser::register`] takes from the hub.
    setup: OnceLock<Setup>,
}

struct Setup {
    /// Absent without the web interface, which shows the cards.
    requests: Option<Arc<fronde_requests::Requests>>,
    package: package::Package,
}

#[derive(Default)]
struct StateData {
    pairing: Option<(String, Instant)>,
    connected: BTreeMap<String, Arc<Connection>>,
    /// The install card of each topic, by request number.
    setup_cards: HashMap<String, u64>,
}

impl StateData {
    fn connected_any(&self) -> bool {
        self.connected
            .values()
            .any(|connection| *connection.shutdown.borrow() == Shutdown::Running)
    }

    fn is_current(&self, id: &str, connection: &Arc<Connection>) -> bool {
        self.connected
            .get(id)
            .is_some_and(|current| Arc::ptr_eq(current, connection))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shutdown {
    Running,
    Replaced,
    Revoked,
    Disconnected,
}

pub(super) struct Connection {
    send: mpsc::Sender<Value>,
    cancel: mpsc::UnboundedSender<String>,
    shutdown: watch::Sender<Shutdown>,
    next: AtomicU64,
    pending: Mutex<HashMap<String, PendingRequest>>,
}

#[derive(Debug)]
pub(super) enum Failure {
    Disconnected,
    NoPairedDevice,
    Ambiguous(Vec<String>),
    DeviceLookup,
    Timeout,
    TooLarge,
    Invalid,
    CardClosed,
    OriginNotPermitted(Option<Origin>),
    RedirectOutsideService(Origin),
    WriteOutcomeUnknown(Box<Failure>),
    Rejected {
        code: String,
        message: Option<String>,
    },
}

impl Failure {
    fn rejected(code: &str) -> Self {
        Self::Rejected {
            code: code.into(),
            message: None,
        }
    }

    pub(super) fn hint(&self) -> String {
        match self {
            Self::Disconnected => DISCONNECTED,
            Self::NoPairedDevice => "Pair a browser device at /auth/browser, then try again.",
            Self::Ambiguous(devices) => return format!(
                "Connected browser devices: {}. Select a device identifier with the Fronde-Browser-Device header, --device on the command line or device in the tool arguments.",
                devices.join(", ")
            ),
            Self::DeviceLookup => "Check the node database before selecting a browser device.",
            Self::Timeout => "The browser did not answer in time. Check its popup and the site.",
            Self::TooLarge => "The browser request is too large. Send less data.",
            Self::Invalid => {
                "The browser returned an invalid answer. Update the extension and retry."
            }
            Self::CardClosed => "The connection card closed. Ask again if the user still needs it.",
            Self::OriginNotPermitted(Some(origin)) => return format!(
                "The browser needs permission for {origin}. Call browser_navigate on this origin and approve it in the extension."
            ),
            Self::OriginNotPermitted(None) => "Approve the site in the Fronde extension and retry.",
            Self::RedirectOutsideService(origin) => return format!(
                "The redirect origin {origin} is outside this service. Use a configured service origin or call browser_navigate on {origin}."
            ),
            Self::WriteOutcomeUnknown(_) => WRITE_OUTCOME_UNKNOWN,
            Self::Rejected { code, message } => {
                if let Some(message) = message {
                    return message.clone();
                }
                match code.as_str() {
                    "declined" => "The user declined in the browser. Continue without this action.",
                    "no_such_tab" => {
                        "Open a tab with browser_open and use its tab number, or ask for the user's tab with browser_request_tab."
                    }
                    "no_such_element" => "Read a fresh browser snapshot and choose a visible element.",
                    "paused" => {
                        "The owner paused this tab. Ask them to resume it with \"Reprendre\" on the page or in the extension popup, then try again."
                    }
                    "timeout" => "The browser action timed out. Check the site and retry.",
                    "unknown_placeholder" => {
                        "Open the site and let it make its requests, then try again."
                    }
                    "too_large" => "The browser action exceeded its size limit. Use a smaller request.",
                    "invalid_request" => "Check the browser tool arguments and try again.",
                    "tab_moved" => "The tab moved to another origin: take a new snapshot, then try again.",
                    "unsupported" => "Update the Fronde browser extension and try again.",
                    _ => "The browser action failed. Check the site in the browser before retrying.",
                }
            }
        }
        .into()
    }
}

struct PendingRequest {
    reply: oneshot::Sender<Result<Value, Failure>>,
    dispatched: Arc<AtomicBool>,
}

struct Pending<'a> {
    connection: &'a Connection,
    id: String,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self
            .connection
            .pending
            .lock()
            .unwrap()
            .remove(&self.id)
            .is_some_and(|request| request.dispatched.load(Ordering::Relaxed))
        {
            let _ = self.connection.cancel.send(self.id.clone());
        }
    }
}

impl Connection {
    pub(super) async fn call(&self, request: Value, wait: Duration) -> Result<Value, Failure> {
        self.call_tracked(request, wait, Arc::default()).await
    }

    pub(super) async fn call_tracked(
        &self,
        request: Value,
        wait: Duration,
        dispatched: Arc<AtomicBool>,
    ) -> Result<Value, Failure> {
        self.call_with_confirmation(request, wait, dispatched, std::future::pending())
            .await
    }

    async fn call_with_confirmation(
        &self,
        mut request: Value,
        wait: Duration,
        dispatched: Arc<AtomicBool>,
        confirmation: impl Future<Output = Result<(), Failure>>,
    ) -> Result<Value, Failure> {
        let mut shutdown = self.shutdown.subscribe();
        if *shutdown.borrow() != Shutdown::Running {
            return Err(Failure::Disconnected);
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        request["id"] = json!(id);
        let (send, receive) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            id.clone(),
            PendingRequest {
                reply: send,
                dispatched,
            },
        );
        let _pending = Pending {
            connection: self,
            id: id.clone(),
        };
        tokio::select! {
            biased;
            result = timeout(wait, async {
                self.send.send(request).await.map_err(|_| Failure::Disconnected)?;
                let mut receive = receive;
                tokio::select! {
                    biased;
                    result = &mut receive => result.map_err(|_| Failure::Disconnected)?,
                    confirmed = confirmation => {
                        confirmed?;
                        self.send
                            .send(json!({"type": "confirm_sign_in", "id": id}))
                            .await
                            .map_err(|_| Failure::Disconnected)?;
                        receive.await.map_err(|_| Failure::Disconnected)?
                    }
                }
            }) => result.map_err(|_| Failure::Timeout)?,
            _ = shutdown.changed() => Err(Failure::Disconnected),
        }
    }

    fn result(&self, result: Incoming) -> Result<(), Failure> {
        let Incoming::Result {
            id,
            ok,
            value,
            error,
        } = result
        else {
            return Err(Failure::Invalid);
        };
        let answer = match (ok, value, error) {
            (true, Some(value), _) => Ok(value),
            (false, _, Some(error)) if error.code == "origin_not_permitted" => {
                Err(Failure::OriginNotPermitted(
                    error
                        .origin
                        .as_deref()
                        .and_then(|origin| Origin::parse(origin).ok()),
                ))
            }
            (false, _, Some(error)) => {
                let message = error
                    .message
                    .filter(|_| {
                        matches!(
                            error.code.as_str(),
                            "failed" | "invalid_request" | "timeout" | "tab_moved"
                        )
                    })
                    .map(|message| {
                        let mut notes = fronde_protocol::text::Notes::default();
                        fronde_protocol::text::line(&message, 512, &mut notes)
                    })
                    .filter(|message| !message.is_empty());
                Err(Failure::Rejected {
                    code: error.code,
                    message,
                })
            }
            _ => Err(Failure::Invalid),
        };
        let mut pending = self.pending.lock().unwrap();
        if pending
            .get(&id)
            .is_some_and(|request| request.dispatched.load(Ordering::Relaxed))
            && let Some(request) = pending.remove(&id)
        {
            let _ = request.reply.send(answer);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Identity {
    name: String,
    browser: String,
    extension_version: String,
}

#[derive(Deserialize)]
struct BrowserError {
    code: String,
    message: Option<String>,
    origin: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Incoming {
    Pair {
        protocol: u32,
        code: String,
        device: Identity,
    },
    Hello {
        protocol: u32,
        device_id: String,
        device_token: String,
        #[serde(rename = "device")]
        _device: Identity,
    },
    Unpair,
    Ping,
    Result {
        id: String,
        ok: bool,
        value: Option<Value>,
        error: Option<BrowserError>,
    },
    #[serde(other)]
    Unknown,
}

impl Browser {
    pub(super) fn new(database: DatabaseConnection) -> Self {
        Self {
            database,
            state: AsyncMutex::default(),
            setup: OnceLock::new(),
        }
    }

    /// The signed Firefox package to serve, if there is one.
    fn package(&self) -> Option<std::path::PathBuf> {
        self.setup.get()?.package.path()
    }

    pub(super) fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/ws/browser", get(upgrade))
            .with_state(self)
    }

    pub(super) async fn connection(
        &self,
        device: Option<&str>,
    ) -> Result<Arc<Connection>, Failure> {
        let state = self.state.lock().await;
        let running =
            |connection: &&Arc<Connection>| *connection.shutdown.borrow() == Shutdown::Running;
        let mut connected = state.connected.values().filter(running);
        let selected = match device {
            Some(id) => state.connected.get(id).filter(running),
            None => connected.next(),
        };
        let ambiguous = device.is_none() && connected.next().is_some();
        if let Some(connection) = selected.filter(|_| !ambiguous) {
            return Ok(connection.clone());
        }

        let devices = browser_devices::list(&self.database)
            .await
            .map_err(|_| Failure::DeviceLookup)?;
        if ambiguous {
            return Err(Failure::Ambiguous(
                devices
                    .into_iter()
                    .filter(|device| state.connected.get(&device.id).filter(running).is_some())
                    .map(|device| format!("{} ({})", device.id, device.name))
                    .collect(),
            ));
        }
        Err(if devices.is_empty() {
            Failure::NoPairedDevice
        } else {
            Failure::Disconnected
        })
    }

    async fn pairing_code(&self) -> anyhow::Result<String> {
        const ALPHABET: &[u8; 16] = b"ACDEFGHJKMNPQRTW";
        let mut bytes = zeroize::Zeroizing::new([0; 8]);
        fill_random(bytes.as_mut())?;
        let digits: String = bytes
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 15])
            .map(|digit| char::from(ALPHABET[usize::from(digit)]))
            .collect();
        let code = format!(
            "{}-{}-{}-{}",
            &digits[..4],
            &digits[4..8],
            &digits[8..12],
            &digits[12..]
        );
        self.state.lock().await.pairing = Some((code.clone(), Instant::now() + CODE_LIFETIME));
        Ok(code)
    }

    async fn revoke(&self, id: &str) -> anyhow::Result<()> {
        let mut state = self.state.lock().await;
        browser_devices::remove(&self.database, id).await?;
        if let Some(connection) = state.connected.remove(id) {
            connection.shutdown.send_replace(Shutdown::Revoked);
        }
        Ok(())
    }

    async fn unpair(&self, id: &str, connection: &Arc<Connection>) -> anyhow::Result<()> {
        let mut state = self.state.lock().await;
        if state.is_current(id, connection) {
            browser_devices::remove(&self.database, id).await?;
            state.connected.remove(id);
            connection.shutdown.send_replace(Shutdown::Disconnected);
        }
        Ok(())
    }

    async fn authenticate(
        &self,
        incoming: Incoming,
        connection: Arc<Connection>,
    ) -> anyhow::Result<Auth> {
        let mut state = self.state.lock().await;
        let (id, reply) = match incoming {
            Incoming::Pair {
                protocol: PROTOCOL_VERSION,
                code,
                device,
            } => {
                let code = code.replace(char::is_whitespace, "");
                let valid = state.pairing.as_ref().is_some_and(|(issued, expires)| {
                    *expires > Instant::now()
                        && bool::from(issued.as_bytes().ct_eq(code.as_bytes()))
                });
                if !valid
                    || !matches!(device.browser.as_str(), "chrome" | "edge" | "firefox")
                    || !valid_label(&device.name)
                    || !valid_label(&device.extension_version)
                {
                    return Ok(Auth::Refused(
                        "bad_code",
                        "Create a new code on the node and check the device name.",
                    ));
                }
                let id = random_text::<16>()?;
                let token: SecretString = random_text::<32>()?.into();
                let hash = Sha256::digest(token.expose_secret().as_bytes());
                browser_devices::add(
                    &self.database,
                    browser_devices::Device {
                        id: id.clone(),
                        name: device.name,
                        browser: device.browser,
                        extension_version: device.extension_version,
                        token_hash: hash.to_vec(),
                    },
                )
                .await?;
                state.pairing = None;
                (
                    id.clone(),
                    json!({"type": "paired", "device_id": id, "device_token": token.expose_secret()}),
                )
            }
            Incoming::Hello {
                protocol: PROTOCOL_VERSION,
                device_id,
                device_token,
                ..
            } => {
                let token: SecretString = device_token.into();
                let hash = Sha256::digest(token.expose_secret().as_bytes());
                let valid = browser_devices::find(&self.database, &device_id)
                    .await?
                    .is_some_and(|device| bool::from(device.token_hash.ct_eq(hash.as_slice())));
                if !valid {
                    return Ok(Auth::Refused(
                        "unknown_device",
                        "Pair this browser with a new code.",
                    ));
                }
                (device_id, json!({"type": "welcome"}))
            }
            Incoming::Pair { .. } | Incoming::Hello { .. } => {
                return Ok(Auth::Refused(
                    "unsupported_protocol",
                    "Use a node and extension that support the same protocol version.",
                ));
            }
            _ => {
                return Ok(Auth::Refused(
                    "unknown_device",
                    "Pair the extension or connect with its device token.",
                ));
            }
        };
        if let Some(older) = state.connected.insert(id.clone(), connection) {
            older.shutdown.send_replace(Shutdown::Replaced);
        }
        Ok(Auth::Accepted { id, reply })
    }
}

fn valid_label(label: &str) -> bool {
    !label.trim().is_empty() && label.len() <= 120 && !label.chars().any(char::is_control)
}

fn random_text<const N: usize>() -> anyhow::Result<String> {
    let mut bytes = zeroize::Zeroizing::new([0; N]);
    fill_random(bytes.as_mut())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes.as_slice()))
}

fn fill_random(bytes: &mut [u8]) -> anyhow::Result<()> {
    getrandom::fill(bytes)
        .map_err(|_| anyhow::anyhow!("Cannot generate a browser pairing credential."))
}

enum Auth {
    Accepted { id: String, reply: Value },
    Refused(&'static str, &'static str),
}

async fn upgrade(
    State(browser): State<Arc<Browser>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if origins.next().is_some_and(|origin| {
        !origin.to_str().ok().is_some_and(|value| {
            value
                .strip_prefix("chrome-extension://")
                .or_else(|| value.strip_prefix("moz-extension://"))
                .is_some_and(|host| {
                    !host.is_empty()
                        && host
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
        })
    }) || origins.next().is_some()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    upgrade
        .max_frame_size(FRAME_LIMIT)
        .max_message_size(FRAME_LIMIT)
        .on_upgrade(move |socket| session(browser, socket))
}

async fn send(socket: &mut WebSocket, value: Value) -> Result<(), Failure> {
    let text = value.to_string();
    if text.len() > FRAME_LIMIT {
        return Err(Failure::TooLarge);
    }
    timeout(SEND_TIMEOUT, socket.send(Message::Text(text.into())))
        .await
        .map_err(|_| Failure::Timeout)?
        .map_err(|_| Failure::Disconnected)
}

async fn session(browser: Arc<Browser>, mut socket: WebSocket) {
    let (send_queue, mut queued) = mpsc::channel(16);
    let (shutdown, mut closing) = watch::channel(Shutdown::Running);
    let (cancel, mut cancelled) = mpsc::unbounded_channel();
    let connection = Arc::new(Connection {
        send: send_queue,
        cancel,
        shutdown,
        next: AtomicU64::new(1),
        pending: Mutex::default(),
    });
    let incoming = match timeout(SEND_TIMEOUT, async {
        while let Some(Ok(message)) = socket.recv().await {
            if let Message::Text(text) = message {
                match serde_json::from_str(&text) {
                    Ok(Incoming::Unknown) => continue,
                    result => return result.ok(),
                }
            }
        }
        None
    })
    .await
    {
        Ok(Some(incoming)) => incoming,
        _ => return,
    };
    let (id, reply) = match browser.authenticate(incoming, connection.clone()).await {
        Ok(Auth::Accepted { id, reply }) => (id, reply),
        Ok(Auth::Refused(reason, message)) => {
            let _ = send(
                &mut socket,
                json!({"type":"refused", "reason":reason, "message":message}),
            )
            .await;
            return;
        }
        Err(_) => {
            tracing::error!("Cannot authenticate the browser device. Check the node database.");
            return;
        }
    };
    if send(&mut socket, reply).await.is_ok() {
        browser.close_setup_cards().await;
        let idle = tokio::time::sleep(KEEPALIVE);
        tokio::pin!(idle);
        loop {
            tokio::select! {
                biased;
                _ = closing.changed() => {
                    let revoked = *closing.borrow() == Shutdown::Revoked;
                    if revoked {
                        let _ = send(&mut socket, json!({"type":"revoked"})).await;
                    }
                    break;
                }
                () = &mut idle => break,
                message = socket.recv() => {
                    match message {
                        Some(Ok(Message::Text(text))) => {
                            idle.as_mut().reset(Instant::now() + KEEPALIVE);
                            match serde_json::from_str(&text) {
                                Ok(Incoming::Ping) => {
                                    if send(&mut socket, json!({"type":"pong"})).await.is_err() { break; }
                                }
                                Ok(Incoming::Unpair) => {
                                    if browser.unpair(&id, &connection).await.is_err() {
                                        tracing::error!("Cannot remove a browser device. Check the node database.");
                                    }
                                    break;
                                }
                                Ok(result @ Incoming::Result { .. }) => { let _ = connection.result(result); }
                                _ => {}
                            }
                        }
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => {
                            idle.as_mut().reset(Instant::now() + KEEPALIVE);
                        }
                        Some(Ok(Message::Binary(_))) => continue,
                        _ => break,
                    }
                }
                Some(id) = cancelled.recv() => {
                    if send(&mut socket, json!({"type":"cancel", "id": id})).await.is_err() { break; }
                }
                Some(request) = queued.recv() => {
                    let id = request["id"].as_str().unwrap_or_default().to_owned();
                    let text = request.to_string();
                    {
                        let mut pending = connection.pending.lock().unwrap();
                        if text.len() > FRAME_LIMIT {
                            if let Some(request) = pending.remove(&id) {
                                let _ = request.reply.send(Err(Failure::TooLarge));
                            }
                            continue;
                        }
                        let Some(request) = pending.get(&id) else {
                            continue;
                        };
                        // A socket send can fail after part or all of the frame leaves the node.
                        request.dispatched.store(true, Ordering::Relaxed);
                    }
                    if !matches!(timeout(SEND_TIMEOUT, socket.send(Message::Text(text.into()))).await, Ok(Ok(()))) {
                        break;
                    }
                }
            }
        }
    }
    let mut state = browser.state.lock().await;
    if state.is_current(&id, &connection) {
        state.connected.remove(&id);
    }
    connection.shutdown.send_replace(Shutdown::Disconnected);
    connection.pending.lock().unwrap().clear();
}
