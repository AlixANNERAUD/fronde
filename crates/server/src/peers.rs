//! The node's side that accepts the links of other nodes (ADR 0025). Another node pairs once at
//! `POST /node/pair` and keeps a WebSocket open to `GET /node/ws`. The owner's browser opens one
//! of these nodes with a cookie, and this node then relays its requests to it. The page *Mes
//! connexions* reads the machines and the links from `/auth/machines`.

use crate::link::{LinkState, Status};
use crate::web::{Web, same_origin};
use anyhow::{Context as _, bail};
use async_trait::async_trait;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use fronde_db::{DatabaseConnection, peers};
use fronde_link::pairing::{self, CODE_LIFETIME};
use fronde_link::registry::{Node, Registry, Store};
use fronde_link::relay::{
    RelayError, cookies, forward, forward_websocket, is_service_worker, is_websocket,
};
use fronde_protocol::node::{CONNECT_PATH, PAIR_PATH, PairRequest, PairResponse};
use percent_encoding::percent_decode_str;
use serde::Serialize;
use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

/// The cookie that names the machine a browser shows.
const PEER_COOKIE: &str = "fronde_peer";
/// The name of that machine, which the interface reads to say where the owner is.
const PEER_NAME_COOKIE: &str = "fronde_peer_name";
/// How long both cookies last.
const PEER_COOKIE_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// This node's own page that leaves a machine, kept while one is open.
const LEAVE_PATH: &str = "/auth/machines/local";
/// The cookies of this node, which another machine never needs.
const PRIVATE: [&str; 3] = [crate::web::COOKIE, PEER_COOKIE, PEER_NAME_COOKIE];

/// What the accepting side and the interface share.
pub(crate) struct Machines {
    database: DatabaseConnection,
    registry: Arc<Registry>,
    /// The links of this node to others.
    links: Status,
}

impl Machines {
    pub(crate) fn new(database: DatabaseConnection, links: Status) -> Self {
        Self {
            registry: Arc::new(Registry::new(
                Arc::new(PeerStore(database.clone())),
                "accepting node",
            )),
            database,
            links,
        }
    }
}

/// The paired machines of `fronde.db`, for the registry of connected nodes.
struct PeerStore(DatabaseConnection);

fn registered(peer: &peers::Peer) -> Node {
    Node {
        id: peer.id.clone(),
        name: peer.name.clone(),
        token_digest: peer.token_digest.clone(),
    }
}

#[async_trait]
impl Store for PeerStore {
    async fn by_digest(&self, token_digest: &str) -> anyhow::Result<Option<Node>> {
        Ok(peers::by_digest(&self.0, token_digest)
            .await?
            .as_ref()
            .map(registered))
    }

    async fn seen(&self, token_digest: &str) -> anyhow::Result<bool> {
        Ok(peers::seen(&self.0, token_digest).await?)
    }
}

/// Keeps the digest of a new code in `database`, and returns the code that the owner types.
async fn new_code(database: &DatabaseConnection) -> anyhow::Result<String> {
    let (code, digest) = pairing::new_code()?;
    peers::add_code(database, &digest, Utc::now() + CODE_LIFETIME).await?;
    Ok(code)
}

/// `fronde pair code`: makes a pairing code and writes it with the command that uses it. The node
/// can run meanwhile.
pub async fn pairing_code(
    config: &fronde_hub::config::Config,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    if config.web.is_none() {
        bail!("the configuration has no [web]: other nodes show this node's chat, so add [web]");
    }
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let database = fronde_db::open(&config.data.dir).await?;
    let code = new_code(&database)
        .await
        .context("cannot make a pairing code")?;
    database.close().await?;
    let minutes = CODE_LIFETIME.as_secs() / 60;
    writeln!(out, "{code}")?;
    writeln!(
        out,
        "valid {minutes} minutes, for one use. On the other machine, stop `fronde serve`, then run:\n  \
         fronde link <address of this node> --code {code} --config <its fronde.toml>"
    )?;
    Ok(())
}

/// The endpoints of the other nodes: no sign-in, since a code or a token protects them.
pub(crate) fn node_routes(machines: Arc<Machines>) -> Router {
    Router::new()
        .route(PAIR_PATH, post(pair))
        .route(CONNECT_PATH, get(connect))
        .with_state(machines)
}

async fn connect(
    State(machines): State<Arc<Machines>>,
    headers: HeaderMap,
    upgrade: axum::extract::ws::WebSocketUpgrade,
) -> Response {
    machines.registry.clone().accept(&headers, upgrade).await
}

fn refuse(why: impl Into<String>) -> Response {
    (StatusCode::FORBIDDEN, why.into()).into_response()
}

fn failed(error: impl std::fmt::Display) -> Response {
    tracing::error!("cannot manage the paired machines: {error}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "the node cannot do this now; see its log",
    )
        .into_response()
}

/// `POST /node/pair`: another node uses a pairing code and gets its token.
async fn pair(State(machines): State<Arc<Machines>>, Json(request): Json<PairRequest>) -> Response {
    if let Err(why) = pairing::check(&request) {
        return refuse(why);
    }
    match crate::link::node_id(&machines.database).await {
        Ok(own) if own == request.node_id => return refuse("a node cannot pair with itself"),
        Ok(_) => {}
        Err(error) => return failed(error),
    }
    let (token, token_digest) = match pairing::new_token() {
        Ok(token) => token,
        Err(error) => return failed(error),
    };
    let node = peers::Pairing {
        id: request.node_id.clone(),
        name: request.name.trim().to_owned(),
        platform: request.platform.clone(),
        token_digest,
    };
    match peers::pair(
        &machines.database,
        &pairing::code_digest(&request.code),
        node,
    )
    .await
    {
        Ok(true) => {
            if let Err(error) = machines.registry.disconnect_revoked(&request.node_id).await {
                tracing::warn!("cannot close a replaced node's connection: {error:#}");
            }
            tracing::info!("paired with the node {}", request.name.trim());
            (
                [(header::CACHE_CONTROL, "no-store")],
                Json(PairResponse { token }),
            )
                .into_response()
        }
        Ok(false) => refuse(
            "the pairing code is wrong, used or expired; make a new one on this node's page Mes \
             connexions, or with `fronde pair code`",
        ),
        Err(error) => failed(error),
    }
}

/// The interface's pages for the machines, on the local node and on a relayed one.
pub(crate) fn routes(machines: Arc<Machines>) -> Router<Arc<Web>> {
    Router::new()
        .route("/auth/machines", get(list))
        .route("/auth/machines/code", post(code))
        .route("/auth/machines/{id}/open", post(open))
        .route("/auth/machines/{id}/remove", post(remove))
        .route(LEAVE_PATH, get(leave))
        .layer(axum::Extension(machines))
}

#[derive(Serialize)]
struct MachineList {
    peers: Vec<PeerRow>,
    links: Vec<LinkState>,
    /// False on a relayed page: a machine opened through a node cannot open another one.
    can_open: bool,
}

#[derive(Serialize)]
struct PeerRow {
    id: String,
    name: String,
    platform: String,
    connected: bool,
    /// The address that the machine used to connect.
    route: Option<String>,
    last_seen: Option<DateTime<Utc>>,
}

async fn list(
    State(web): State<Arc<Web>>,
    axum::Extension(machines): axum::Extension<Arc<Machines>>,
    headers: HeaderMap,
) -> Response {
    if !web.signed_in(&headers) {
        return Redirect::to("/sign-in").into_response();
    }
    let paired = match peers::list(&machines.database).await {
        Ok(paired) => paired,
        Err(error) => return failed(error),
    };
    let mut rows = Vec::with_capacity(paired.len());
    for peer in paired {
        let connection = machines.registry.connection(&registered(&peer)).await;
        rows.push(PeerRow {
            connected: connection.is_some(),
            route: connection.and_then(|connection| connection.route),
            id: peer.id,
            name: peer.name,
            platform: peer.platform,
            last_seen: peer.last_seen,
        });
    }
    let list = MachineList {
        peers: rows,
        links: machines.links.list(),
        can_open: !web.relayed,
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(list)).into_response()
}

/// The check of each form: signed in, and sent by a page of this node.
fn from_own_page(web: &Web, headers: &HeaderMap) -> bool {
    web.signed_in(headers) && same_origin(headers, web.secure_cookie)
}

async fn code(
    State(web): State<Arc<Web>>,
    axum::Extension(machines): axum::Extension<Arc<Machines>>,
    headers: HeaderMap,
) -> Response {
    if !from_own_page(&web, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match new_code(&machines.database).await {
        Ok(code) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({ "code": code })),
        )
            .into_response(),
        Err(error) => failed(error),
    }
}

async fn remove(
    State(web): State<Arc<Web>>,
    axum::Extension(machines): axum::Extension<Arc<Machines>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !from_own_page(&web, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match peers::remove(&machines.database, &id).await {
        Ok(true) => {
            machines.registry.disconnect_removed(&id).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => failed(error),
    }
}

fn peer_cookie(
    web: &Web,
    name: &str,
    value: &str,
    lifetime: Duration,
    hidden: bool,
) -> HeaderValue {
    let secure = if web.secure_cookie { "; Secure" } else { "" };
    let hidden = if hidden { "; HttpOnly" } else { "" };
    let cookie = format!(
        "{name}={value}{hidden}; SameSite=Lax; Path=/; Max-Age={}{secure}",
        lifetime.as_secs()
    );
    HeaderValue::from_str(&cookie).expect("an identifier, an encoded name and ASCII attributes")
}

/// Shows the machine `id` in this browser from now on.
async fn open(
    State(web): State<Arc<Web>>,
    axum::Extension(machines): axum::Extension<Arc<Machines>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if web.relayed || !from_own_page(&web, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let peer = match peers::find(&machines.database, &id).await {
        Ok(Some(peer)) => peer,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return failed(error),
    };
    // The interface decodes it with `decodeURIComponent`, which keeps `+` as it is.
    let name: String = url::form_urlencoded::byte_serialize(peer.name.as_bytes()).collect();
    let name = name.replace('+', "%20");
    let mut response = StatusCode::NO_CONTENT.into_response();
    let set = response.headers_mut();
    set.append(
        header::SET_COOKIE,
        peer_cookie(&web, PEER_COOKIE, &peer.id, PEER_COOKIE_LIFETIME, true),
    );
    set.append(
        header::SET_COOKIE,
        peer_cookie(&web, PEER_NAME_COOKIE, &name, PEER_COOKIE_LIFETIME, false),
    );
    response
}

/// Shows this node again. It only forgets a choice of the browser, so it needs no sign-in.
async fn leave(State(web): State<Arc<Web>>) -> Response {
    let mut response = Redirect::to("/").into_response();
    for (name, hidden) in [(PEER_COOKIE, true), (PEER_NAME_COOKIE, false)] {
        response.headers_mut().append(
            header::SET_COOKIE,
            peer_cookie(&web, name, "", Duration::ZERO, hidden),
        );
    }
    response
}

fn unreachable_machine(error: RelayError) -> Response {
    tracing::debug!("a request to a paired machine failed: {error}");
    (StatusCode::BAD_GATEWAY, offline_page("cette machine")).into_response()
}

/// The page of a machine that does not answer, with the way back.
fn offline_page(name: &str) -> Html<String> {
    let name = name
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    Html(format!(
        "<!doctype html><html lang=\"fr\"><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width\"><title>Machine hors ligne</title><body><h1>{name} est \
         hors ligne</h1><p>Vérifie que Fronde tourne sur cette machine.</p><p><a \
         href=\"{LEAVE_PATH}\">Revenir à ce nœud</a></p></body></html>"
    ))
}

/// Relays the requests of the signed-in browser that opened a machine. Every other request is
/// this node's.
pub(crate) async fn relay(
    State((web, machines)): State<(Arc<Web>, Arc<Machines>)>,
    request: Request,
    next: Next,
) -> Response {
    let Some(id) = cookies(request.headers(), PEER_COOKIE)
        .next()
        .map(str::to_owned)
    else {
        return next.run(request).await;
    };
    // This node's own rules answer a browser that is not signed in.
    if request.uri().path() == LEAVE_PATH || !web.signed_in(request.headers()) {
        return next.run(request).await;
    }
    let websocket = is_websocket(request.headers());
    // The request is moved to the machine: the sign-in cookie is renewed from its headers.
    let headers = request.headers().clone();
    let signals = websocket.then(|| (web.signed_out.subscribe(), machines.registry.revocations()));
    let peer = match peers::find(&machines.database, &id).await {
        Ok(Some(peer)) => peer,
        // A machine that was removed: back to this node.
        Ok(None) => return next.run(request).await,
        Err(error) => return failed(error),
    };
    if is_service_worker(&percent_decode_str(request.uri().path()).decode_utf8_lossy()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let node = registered(&peer);
    let Some(connection) = machines.registry.connection(&node).await else {
        return (StatusCode::SERVICE_UNAVAILABLE, offline_page(&peer.name)).into_response();
    };
    if let Some((mut signed_out, revoked)) = signals {
        if !same_origin(request.headers(), web.secure_cookie) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let closed = {
            let machines = machines.clone();
            async move {
                tokio::select! {
                    _ = signed_out.changed() => {}
                    () = machines.registry.removal(revoked, &node) => {}
                }
            }
        };
        let mut response = forward_websocket(connection.sender, request, &PRIVATE, closed)
            .await
            .unwrap_or_else(unreachable_machine);
        web.renew(&headers, &mut response);
        return response;
    }
    let mut response = forward(connection.sender, request, &PRIVATE)
        .await
        .unwrap_or_else(unreachable_machine);
    web.renew(&headers, &mut response);
    response
        .headers_mut()
        .append(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    response
}
