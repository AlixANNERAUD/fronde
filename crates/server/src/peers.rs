//! The node's side that accepts the links of other nodes (ADR 0025). Another node pairs once at
//! `POST /node/pair` and keeps a WebSocket open to `GET /node/ws`. The owner's browser opens one
//! of these nodes on an origin of its own ([`origin`]). The page *Mes connexions* reads the
//! machines and the links from `/auth/machines`.

mod origin;

pub(crate) use origin::{peer_host, relay};

use crate::link::{LinkState, Status};
use crate::web::{Web, for_loopback_host, same_origin};
use anyhow::{Context as _, bail};
use async_trait::async_trait;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use fronde_db::{DatabaseConnection, peers};
use fronde_link::pairing::{self, Attempts, CODE_LIFETIME};
use fronde_link::registry::{Node, Registry, Store};
use fronde_protocol::node::{CONNECT_PATH, PAIR_PATH, PairRequest, PairResponse};
use serde::Serialize;
use std::io::Write;
use std::sync::Arc;

/// What the accepting side and the interface share.
pub(crate) struct Machines {
    database: DatabaseConnection,
    registry: Arc<Registry>,
    /// The links of this node to others.
    links: Status,
    /// The browsers that opened one of these machines.
    pub(crate) sessions: origin::Sessions,
    attempts: Attempts,
}

impl Machines {
    pub(crate) fn new(database: DatabaseConnection, links: Status) -> anyhow::Result<Self> {
        Ok(Self {
            registry: Arc::new(Registry::new(
                Arc::new(PeerStore(database.clone())),
                "accepting node",
            )),
            database,
            links,
            sessions: origin::Sessions::new()?,
            attempts: Attempts::default(),
        })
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
    let Some(attempt) = machines.attempts.begin() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "another pairing attempt is being checked; try again",
        )
            .into_response();
    };
    match peers::use_code(&machines.database, &pairing::code_digest(&request.code)).await {
        Ok(true) => {}
        Ok(false) => {
            attempt.failed().await;
            return refuse(
                "the pairing code is wrong, used or expired; make a new one on this node's page \
                 Mes connexions, or with `fronde pair code`",
            );
        }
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
    if let Err(error) = peers::add(&machines.database, node).await {
        return failed(error);
    }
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

/// Bound to the one-use handover, never a URL supplied by the browser or a machine.
#[derive(Clone, Copy)]
enum Destination {
    Home,
    NewConversation,
}

/// The interface's pages for the machines, on the local node and on a relayed one.
pub(crate) fn routes(machines: Arc<Machines>) -> Router<Arc<Web>> {
    Router::new()
        .route("/auth/machines", get(list))
        .route("/auth/machines/code", post(code))
        .route(
            "/auth/machines/{id}/open",
            post(open).layer(axum::Extension(Destination::Home)),
        )
        .route(
            "/auth/machines/{id}/new",
            post(open).layer(axum::Extension(Destination::NewConversation)),
        )
        .route("/auth/machines/{id}/remove", post(remove))
        .layer(axum::Extension(machines))
}

#[derive(Serialize)]
struct MachineList {
    peers: Vec<PeerRow>,
    links: Vec<LinkState>,
    /// False unless this page is on this node itself at a loopback address, and sign-in is
    /// enabled. A relayed page cannot open another machine.
    can_open: bool,
}

#[derive(Serialize)]
struct PeerRow {
    id: String,
    name: String,
    platform: String,
    connected: bool,
    can_start: bool,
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
            can_start: connection.as_ref().is_some_and(|link| link.can_start),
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
        can_open: opens_machines(&web, &headers),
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

/// Whether a machine can open from the page that sent `headers`.
fn opens_machines(web: &Web, headers: &HeaderMap) -> bool {
    // The remote node trusts this node to authenticate the owner before handing the browser over.
    !web.relayed && web.sign_in.is_some() && for_loopback_host(headers)
}

/// The address that shows the machine on its own origin with a token that works once.
async fn open(
    State(web): State<Arc<Web>>,
    axum::Extension(machines): axum::Extension<Arc<Machines>>,
    axum::Extension(destination): axum::Extension<Destination>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !opens_machines(&web, &headers) || !from_own_page(&web, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let peer = match peers::find(&machines.database, &id).await {
        Ok(Some(peer)) => peer,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(error) => return failed(error),
    };
    // The list can be five seconds old. Never send a new conversation to a fallback machine.
    if matches!(destination, Destination::NewConversation) {
        let Some(link) = machines.registry.connection(&registered(&peer)).await else {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        };
        if !link.can_start {
            return StatusCode::CONFLICT.into_response();
        }
    }
    let home = headers
        .get(header::ORIGIN)
        .and_then(|origin| origin.to_str().ok())
        .unwrap_or_default();
    let token = match machines.sessions.hand_over(&peer.id, home, destination) {
        Ok(token) => token,
        Err(error) => return failed(error),
    };
    let Some(url) = origin::entry_address(&headers, &peer.id, &token) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({ "url": url })),
    )
        .into_response()
}
