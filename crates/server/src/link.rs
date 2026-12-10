//! The node's side of its links (ADR 0023, ADR 0025). `fronde link` pairs the node once with a
//! central or with another node, and [`run`] keeps a WebSocket open to it. The binary messages
//! of that WebSocket carry one HTTP/2 connection, on which the node is the server: the target
//! sends the requests of the owner's browser, and the node answers them with its chat, as on
//! loopback.

use anyhow::{Context as _, bail};
use axum::Router;
use bytes::Bytes;
use fronde_hub::config::{CENTRAL_LINK, Config, Secret, route_origin};
use fronde_hub::origin::Origin;
use fronde_protocol::node::{
    CONNECT_PATH, NODE_PROTOCOL, NODE_PROTOCOL_HEADER, PAIR_PATH, PairRequest, PairResponse,
};
use futures::{SinkExt as _, StreamExt as _, future::ready};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use secrecy::{ExposeSecret as _, SecretString};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_util::io::{CopyToBytes, SinkWriter, StreamReader};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, value};
use url::Url;
use zeroize::Zeroizing;

/// Where the node keeps its identifier in `kv`. The name dates from the central, which was the
/// only target.
const NODE_ID_SCOPE: &str = "central";
const NODE_ID_KEY: &str = "node_id";

/// The scope of the link tokens, apart from the stored secrets that sources can read. The name
/// dates from the central.
const SECRET_SCOPE: &str = "central";

/// How often the node pings the target, and how long it waits for the answer before it closes
/// the connection and connects again.
const PING: Duration = Duration::from_secs(20);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// The first and the longest wait before the node connects again.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The node's identifier for its targets: a UUID made once and kept in `fronde.db`.
pub(crate) async fn node_id(db: &fronde_db::DatabaseConnection) -> anyhow::Result<String> {
    if let Some(id) = fronde_db::kv::get(db, NODE_ID_SCOPE, NODE_ID_KEY).await? {
        return String::from_utf8(id).context("the node identifier in fronde.db is not text");
    }
    let id = uuid::Uuid::new_v4().to_string();
    fronde_db::kv::set(
        db,
        NODE_ID_SCOPE,
        NODE_ID_KEY,
        id.clone().into_bytes(),
        None,
    )
    .await?;
    Ok(id)
}

/// What `fronde link` pairs with.
pub struct Pairing {
    /// The addresses of the target, in the owner's order.
    pub addresses: Vec<String>,
    /// The one-time code that the target showed.
    pub code: String,
    /// The name that the target shows for this node; the machine's name by default.
    pub name: Option<String>,
    /// The name of the link in the configuration; by default that of a link that already has one
    /// of the addresses, else one made from the first address.
    pub link_name: Option<String>,
}

/// `fronde link`: pairs this node with the central or the node of `pairing` through the first
/// address that answers, stores the token it gets as the stored secret of the link, and writes
/// `[links.<name>]` into the configuration file at `path`. The node must be stopped while
/// pairing.
pub async fn link(path: &Path, pairing: Pairing, out: &mut impl Write) -> anyhow::Result<()> {
    let config = fronde_hub::config::load(path)?;
    let mut origins = Vec::new();
    for address in &pairing.addresses {
        let origin = route_origin(address)?;
        if !origins.contains(&origin) {
            origins.push(origin);
        }
    }
    let Some(first) = origins.first() else {
        bail!("give at least one address");
    };
    if config.web.is_none() {
        bail!(
            "{} has no [web]: the target shows this node's chat, so add [web] first",
            path.display()
        );
    }
    let link_name = match &pairing.link_name {
        Some(name) => {
            fronde_db::secrets::check_name(name).context("--link-name")?;
            name.clone()
        }
        None => link_name_for(&config, &origins)?,
    };
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let text = with_link(&text, &link_name, &origins)?;
    // Refused before the code is used, not after.
    check_text(&text, path)?;
    let mode = file_mode(path)?;
    let pair_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(CONNECT_TIMEOUT)
        .build()?;
    crate::warn_if_keychain_off();
    let backends = config.master_key_backends()?;
    fronde_hub::private::prepare_data_dir(&config.data.dir)?;
    let _running = fronde_db::running::claim(&config.data.dir, "fronde link")?;
    fronde_db::master_key::migrate(backends.key_file(), &config.data.dir)?;
    let db = fronde_db::open(&config.data.dir).await?;
    fronde_db::master_key::finish(&db, &backends).await?;
    backends.load(&db).await?;
    let request = PairRequest {
        code: pairing.code,
        node_id: node_id(&db).await?,
        name: pairing.name.unwrap_or_else(host_name),
        platform: std::env::consts::OS.to_owned(),
    };
    let body = serde_json::to_vec(&request)?;
    // The first address that answers: its answer is final, since a code works once.
    let mut unreachable = Vec::new();
    let mut answer = None;
    for origin in &origins {
        let url = Url::parse(&origin.to_string())?.join(PAIR_PATH)?;
        match pair_client
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.clone())
            .send()
            .await
        {
            Ok(response) => {
                answer = Some((origin, response));
                break;
            }
            Err(error) => unreachable.push(format!(
                "cannot reach {origin}: {:#}",
                anyhow::Error::new(error)
            )),
        }
    }
    let Some((origin, response)) = answer else {
        bail!("{}", unreachable.join("; "));
    };
    let status = response.status();
    let body: Zeroizing<Vec<u8>> = Zeroizing::new(response.bytes().await?.into());
    if !status.is_success() {
        bail!(
            "{origin} refused the pairing ({status}): {}",
            String::from_utf8_lossy(&body).trim()
        );
    }
    let PairResponse { token } =
        serde_json::from_slice(&body).context("the answer is not a node token")?;
    let token = SecretString::from(token);
    fronde_db::secrets::store(
        &db,
        &backends,
        SECRET_SCOPE,
        &link_name,
        &format!("link:{link_name}"),
        &token,
    )
    .await?;
    db.close().await?;
    crate::config_edit::write_atomic(path, &text, mode)
        .with_context(|| format!("cannot write {}", path.display()))?;
    writeln!(
        out,
        "linked {} to {first} as [links.{link_name}]; start `fronde serve` to connect",
        request.name
    )?;
    Ok(())
}

/// `fronde route add`: adds `address` after the other routes of the link `name`.
pub fn add_route(
    path: &Path,
    name: &str,
    address: &str,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let origin = route_origin(address)?;
    edit_routes(path, name, |mut routes| {
        if routes.contains(&origin) {
            bail!("[links.{name}] already has {origin}");
        }
        routes.push(origin.clone());
        Ok(routes)
    })?;
    writeln!(
        out,
        "added {origin} to [links.{name}]; restart `fronde serve`"
    )?;
    Ok(())
}

/// `fronde route remove`: removes `address` from the routes of the link `name`.
pub fn remove_route(
    path: &Path,
    name: &str,
    address: &str,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let origin = route_origin(address)?;
    edit_routes(path, name, |mut routes| {
        if !routes.contains(&origin) {
            bail!("[links.{name}] has no route {origin}");
        }
        routes.retain(|route| *route != origin);
        if routes.is_empty() {
            bail!(
                "{origin} is the only route of [links.{name}]: remove that table from the \
                 configuration to end the link"
            );
        }
        Ok(routes)
    })?;
    writeln!(
        out,
        "removed {origin} from [links.{name}]; restart `fronde serve`"
    )?;
    Ok(())
}

fn edit_routes(
    path: &Path,
    name: &str,
    edit: impl FnOnce(Vec<Origin>) -> anyhow::Result<Vec<Origin>>,
) -> anyhow::Result<()> {
    let config = fronde_hub::config::load(path)?;
    let links = config.links();
    let Some(link) = links.iter().find(|link| link.name == name) else {
        let names: Vec<&str> = links.iter().map(|link| link.name.as_str()).collect();
        bail!(
            "no link {name}: {} has the links [{}]",
            path.display(),
            names.join(", ")
        );
    };
    let routes = link
        .routes
        .iter()
        .map(|route| route_origin(route.as_str()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let routes = edit(routes)?;
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let text = with_routes(&text, name, &routes)?;
    check_text(&text, path)?;
    crate::config_edit::write_atomic(path, &text, file_mode(path)?)
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Refuses a configuration `text` that Fronde would not start with.
fn check_text(text: &str, path: &Path) -> anyhow::Result<()> {
    let base = std::path::absolute(path)?;
    let base = base.parent().unwrap_or(Path::new("/"));
    fronde_hub::config::load_str(text, base)
        .context("the configuration would not load with this link")?;
    Ok(())
}

/// The name of the link to the target at `origins`: that of a link that has one of them, so that
/// linking again replaces it, else a name made from the first address.
fn link_name_for(config: &Config, origins: &[Origin]) -> anyhow::Result<String> {
    let links = config.links();
    for link in &links {
        for route in &link.routes {
            if origins.contains(&route_origin(route.as_str())?) {
                return Ok(link.name.clone());
            }
        }
    }
    let host: String = origins
        .first()
        .context("give at least one address")?
        .bare_host()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .take(56)
        .collect();
    let taken = |name: &str| name == CENTRAL_LINK || links.iter().any(|link| link.name == name);
    let mut name = host.clone();
    let mut number = 1;
    while taken(&name) {
        number += 1;
        name = format!("{host}-{number}");
    }
    Ok(name)
}

/// The configuration `text` with `[links.<name>]` naming `routes` and the stored token, the rest
/// kept as written. `[central]` goes when the link replaces it.
fn with_link(text: &str, name: &str, routes: &[Origin]) -> anyhow::Result<String> {
    let mut document = parse(text)?;
    if name == CENTRAL_LINK {
        document.remove("central");
    }
    let mut table = Table::new();
    table["routes"] = value(route_array(routes));
    let mut token = InlineTable::new();
    token.insert("stored", name.into());
    table["token"] = value(token);
    links_table(&mut document)?.insert(name, Item::Table(table));
    Ok(document.to_string())
}

/// The configuration `text` with the routes of the link `name` replaced. A `[central]` table
/// becomes `[links.central]`, which can have several routes.
fn with_routes(text: &str, name: &str, routes: &[Origin]) -> anyhow::Result<String> {
    let mut document = parse(text)?;
    if name == CENTRAL_LINK
        && let Some(central) = document.remove("central")
    {
        let mut table = Table::new();
        table["routes"] = value(Array::new());
        table["token"] = central
            .get("token")
            .cloned()
            .context("[central] has no token")?;
        links_table(&mut document)?.insert(name, Item::Table(table));
    }
    let link = links_table(&mut document)?
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("[links.{name}] is not written as a table"))?;
    link.insert("routes", value(route_array(routes)));
    Ok(document.to_string())
}

fn parse(text: &str) -> anyhow::Result<DocumentMut> {
    text.parse()
        .context("cannot read the configuration as TOML")
}

fn links_table(document: &mut DocumentMut) -> anyhow::Result<&mut Table> {
    let mut implicit = Table::new();
    implicit.set_implicit(true);
    document
        .entry("links")
        .or_insert(Item::Table(implicit))
        .as_table_mut()
        .context("links are not written as [links.<name>] tables")
}

fn route_array(routes: &[Origin]) -> Array {
    routes.iter().map(ToString::to_string).collect()
}

#[cfg(unix)]
fn file_mode(path: &Path) -> anyhow::Result<u32> {
    use std::os::unix::fs::PermissionsExt as _;
    Ok(std::fs::metadata(path)
        .with_context(|| format!("cannot read {}", path.display()))?
        .permissions()
        .mode()
        & 0o777)
}

#[cfg(not(unix))]
fn file_mode(_: &Path) -> anyhow::Result<u32> {
    Ok(0o600)
}

/// The machine's name, as the target shows it when `fronde link` gets no `--name`.
fn host_name() -> String {
    let name = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .unwrap_or_default();
    if name.is_empty() {
        "fronde".to_owned()
    } else {
        name
    }
}

/// A link with its token, as [`run`] keeps it connected.
pub(crate) struct Target {
    pub name: String,
    /// In the owner's order.
    pub routes: Vec<Url>,
    pub token: SecretString,
}

/// Every link of the configuration with its token: a file or a variable as any secret, or the
/// stored secret. That of `[central]` must be stored for the central's origin.
pub(crate) async fn targets(
    config: &Config,
    db: &fronde_db::DatabaseConnection,
    key: Option<&fronde_db::master_key::MasterKey>,
) -> anyhow::Result<Vec<Target>> {
    let mut targets = Vec::new();
    for link in config.links() {
        let table = if link.central_table {
            "[central]".to_owned()
        } else {
            format!("[links.{}]", link.name)
        };
        let token = match &link.token {
            Secret::Stored { stored } => {
                let first = link.routes.first().context("a link has a route")?;
                let relink = format!(
                    "link the node again: `fronde link {} --code <a new code> --link-name {} \
                     --config <your fronde.toml>`",
                    route_origin(first.as_str())?,
                    link.name
                );
                let sealed = fronde_db::secrets::load_sealed(db, SECRET_SCOPE).await?;
                let Some(sealed) = sealed.into_iter().find(|sealed| &sealed.name == stored) else {
                    bail!("{table} token: no secret named {stored} is stored; {relink}");
                };
                // A link has several addresses, so only `[central]` binds its token to one.
                if link.central_table {
                    let origin = route_origin(first.as_str())?.to_string();
                    if sealed.origin != origin && sealed.origin != format!("link:{}", link.name) {
                        bail!(
                            "{table} token: the stored secret {stored} is for {}, not {origin}; \
                             {relink}",
                            sealed.origin
                        );
                    }
                }
                let key = key.context("no master key opens the stored secrets")?;
                sealed.open(key)?
            }
            secret => secret.resolve().with_context(|| format!("{table} token"))?,
        };
        targets.push(Target {
            name: link.name,
            routes: link.routes,
            token,
        });
    }
    Ok(targets)
}

/// Why a link is not connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Problem {
    /// No route answers.
    Unreachable,
    /// The target does not accept the version of the node protocol.
    Rejected,
    /// The target does not know the token: the node must be linked again.
    Refused,
}

/// A link as the interface shows it.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct LinkState {
    pub name: String,
    pub routes: Vec<String>,
    /// The route of the open connection.
    pub active: Option<String>,
    pub problem: Option<Problem>,
}

/// The state of every link, which [`run`] keeps up to date.
#[derive(Clone, Default)]
pub(crate) struct Status(Arc<Mutex<BTreeMap<String, LinkState>>>);

impl Status {
    pub(crate) fn new(targets: &[Arc<Target>]) -> Self {
        let states = targets
            .iter()
            .map(|target| {
                let state = LinkState {
                    name: target.name.clone(),
                    routes: target.routes.iter().map(route_text).collect(),
                    active: None,
                    problem: None,
                };
                (target.name.clone(), state)
            })
            .collect();
        Self(Arc::new(Mutex::new(states)))
    }

    pub(crate) fn list(&self) -> Vec<LinkState> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    fn set(&self, name: &str, active: Option<&Url>, problem: Option<Problem>) {
        if let Some(state) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(name)
        {
            state.active = active.map(route_text);
            state.problem = problem;
        }
    }
}

/// A route without the slash that a URL adds to an origin.
fn route_text(route: &Url) -> String {
    route.as_str().trim_end_matches('/').to_owned()
}

/// Why a connection attempt through one route did not open.
enum Attempt {
    /// The target refused the node token.
    Refused(String),
    /// The target rejected the request.
    BadRequest(String),
    /// The network or the target failed.
    Failed(anyhow::Error),
}

/// Keeps a connection to `target` open, and serves `router` on it. Each time it connects, it
/// tries the routes in order and takes the first that answers, so that it returns to an earlier
/// route at the next connection after that route answers again. A route that refuses the node
/// token gets it no more until the node restarts, and the link stops when every route refused
/// it. After a rejected request it waits 30 seconds; after other failures the wait grows from 1
/// to 30 seconds.
pub(crate) async fn run(target: Arc<Target>, router: Router, status: Status) {
    let name = &target.name;
    let mut wait = FIRST_RETRY;
    let mut refused = HashSet::new();
    loop {
        let mut rejected = false;
        let mut connected = false;
        for (index, route) in target.routes.iter().enumerate() {
            if refused.contains(&index) {
                continue;
            }
            let shown = route_text(route);
            match connect(route, &target.token).await {
                Ok(socket) => {
                    tracing::info!("link {name}: connected through {shown}");
                    status.set(name, Some(route), None);
                    serve(socket, router.clone()).await;
                    tracing::info!("link {name}: the connection through {shown} closed");
                    status.set(name, None, None);
                    connected = true;
                    break;
                }
                Err(Attempt::Refused(why)) => {
                    tracing::warn!(
                        "link {name}: {shown} refused this node: {why}; the token is not sent \
                         there again until Fronde restarts"
                    );
                    refused.insert(index);
                }
                Err(Attempt::BadRequest(why)) => {
                    tracing::warn!("link {name}: {shown} rejected the connection: {why}");
                    rejected = true;
                }
                Err(Attempt::Failed(error)) => {
                    tracing::warn!("link {name}: cannot reach {shown}: {error:#}");
                }
            }
        }
        if connected {
            wait = FIRST_RETRY;
        } else if refused.len() == target.routes.len() {
            tracing::error!("link {name}: every route refused this node; link it again");
            status.set(name, None, Some(Problem::Refused));
            return;
        } else {
            let problem = if !refused.is_empty() {
                Problem::Refused
            } else if rejected {
                wait = LAST_RETRY;
                Problem::Rejected
            } else {
                Problem::Unreachable
            };
            status.set(name, None, Some(problem));
            tracing::info!("link {name}: trying again in {}s", wait.as_secs());
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LAST_RETRY);
    }
}

/// Serves `router` as the HTTP/2 server on `socket` until the connection ends.
async fn serve(socket: Socket, router: Router) {
    let served = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
        .timer(TokioTimer::new())
        .keep_alive_interval(PING)
        .keep_alive_timeout(PING)
        .enable_connect_protocol()
        .serve_connection(
            TokioIo::new(byte_stream(socket)),
            TowerToHyperService::new(router),
        )
        .await;
    if let Err(error) = served {
        tracing::debug!("a link's connection ended: {error}");
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens the WebSocket to the target's `GET /node/ws`, with the node token and this protocol
/// version.
async fn connect(url: &Url, token: &SecretString) -> Result<Socket, Attempt> {
    let mut address = url
        .join(CONNECT_PATH)
        .map_err(|e| Attempt::Failed(e.into()))?;
    let scheme = if address.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    address
        .set_scheme(scheme)
        .map_err(|()| Attempt::Failed(anyhow::anyhow!("cannot make a WebSocket address")))?;
    let mut request = address
        .as_str()
        .into_client_request()
        .map_err(|e| Attempt::Failed(e.into()))?;
    let mut bearer = axum::http::HeaderValue::try_from(format!("Bearer {}", token.expose_secret()))
        .map_err(|_| Attempt::Failed(anyhow::anyhow!("the node token is not valid in a header")))?;
    bearer.set_sensitive(true);
    request
        .headers_mut()
        .insert(axum::http::header::AUTHORIZATION, bearer);
    request.headers_mut().insert(
        NODE_PROTOCOL_HEADER,
        axum::http::HeaderValue::from(NODE_PROTOCOL),
    );
    let connector = tokio_tungstenite::Connector::Rustls(Arc::new(tls_configuration()));
    let attempt =
        tokio_tungstenite::connect_async_tls_with_config(request, None, false, Some(connector));
    let response = tokio::time::timeout(CONNECT_TIMEOUT, attempt)
        .await
        .map_err(|error| Attempt::Failed(error.into()))?;
    match response {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::Error::Http(response))
            if matches!(
                response.status(),
                axum::http::StatusCode::BAD_REQUEST | axum::http::StatusCode::UNAUTHORIZED
            ) =>
        {
            let body = response
                .body()
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or_default();
            let why = format!("{}: {}", response.status(), body.trim());
            if response.status() == axum::http::StatusCode::UNAUTHORIZED {
                Err(Attempt::Refused(why))
            } else {
                Err(Attempt::BadRequest(why))
            }
        }
        Err(error) => Err(Attempt::Failed(error.into())),
    }
}

/// TLS with the web's trust roots, as the components' HTTP gate has.
fn tls_configuration() -> tokio_rustls::rustls::ClientConfig {
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports the default protocol versions")
        .with_root_certificates(tokio_rustls::rustls::RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.into(),
        })
        .with_no_client_auth()
}

/// The binary messages of `socket` as one stream of bytes. A text message, a ping or a pong
/// carries no bytes; a close message ends the stream.
fn byte_stream<S>(
    socket: tokio_tungstenite::WebSocketStream<S>,
) -> impl AsyncRead + AsyncWrite + Send + Unpin + 'static
where
    S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
{
    let (sink, stream) = socket.split();
    let reader = StreamReader::new(
        stream
            .take_while(|message| ready(!matches!(message, Ok(Message::Close(_)))))
            .filter_map(|message| {
                ready(match message {
                    Ok(Message::Binary(bytes)) => Some(Ok(bytes)),
                    Ok(_) => None,
                    Err(error) => Some(Err(io::Error::other(error))),
                })
            }),
    );
    let writer = SinkWriter::new(CopyToBytes::new(
        sink.sink_map_err(io::Error::other)
            .with(|bytes: Bytes| ready(Ok::<_, io::Error>(Message::Binary(bytes)))),
    ));
    tokio::io::join(reader, writer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_bad_request_retries_at_the_longest_interval() {
        use axum::http::StatusCode;
        use axum::routing::get;
        use tokio::time::{Instant, timeout};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let (attempts, mut received) = tokio::sync::mpsc::unbounded_channel();
        let central = Router::new().route(
            CONNECT_PATH,
            get(move || {
                let attempts = attempts.clone();
                async move {
                    let now = Instant::now();
                    let status = if attempts.send(now).is_ok() {
                        StatusCode::BAD_REQUEST
                    } else {
                        StatusCode::UNAUTHORIZED
                    };
                    (status, "update the older of the two")
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, central).await.unwrap() });
        let target = Arc::new(Target {
            name: "central".into(),
            routes: vec![url],
            token: SecretString::from("a node token"),
        });
        let link = tokio::spawn(run(target, Router::new(), Status::default()));
        let first = timeout(CONNECT_TIMEOUT, received.recv())
            .await
            .unwrap()
            .unwrap();
        let second = timeout(LAST_RETRY + CONNECT_TIMEOUT, received.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.duration_since(first), LAST_RETRY);
        received.close();
        timeout(LAST_RETRY + CONNECT_TIMEOUT, link)
            .await
            .unwrap()
            .unwrap();
        server.abort();
    }

    #[tokio::test]
    async fn a_route_that_refuses_the_token_does_not_get_it_again() {
        use axum::extract::ws::WebSocketUpgrade;
        use axum::http::StatusCode;
        use axum::routing::get;
        use std::sync::atomic::{AtomicUsize, Ordering};

        async fn serve(router: Router) -> Url {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
            tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            url
        }
        let refusals = Arc::new(AtomicUsize::new(0));
        let counted = refusals.clone();
        let refusing = serve(Router::new().route(
            CONNECT_PATH,
            get(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                async { (StatusCode::UNAUTHORIZED, "unknown token") }
            }),
        ))
        .await;
        // Accepts, then closes at once: the node connects again after a second.
        let (connections, mut connected) = tokio::sync::mpsc::unbounded_channel();
        let accepting = serve(Router::new().route(
            CONNECT_PATH,
            get(move |upgrade: WebSocketUpgrade| {
                let _ = connections.send(());
                async { upgrade.on_upgrade(|socket| async { drop(socket) }) }
            }),
        ))
        .await;
        let target = Arc::new(Target {
            name: "central".into(),
            routes: vec![refusing, accepting],
            token: SecretString::from("a node token"),
        });
        let link = tokio::spawn(run(target, Router::new(), Status::default()));
        for _ in 0..3 {
            tokio::time::timeout(CONNECT_TIMEOUT, connected.recv())
                .await
                .unwrap()
                .unwrap();
        }
        assert_eq!(refusals.load(Ordering::SeqCst), 1);
        link.abort();
    }

    fn origins(addresses: &[&str]) -> Vec<Origin> {
        addresses
            .iter()
            .map(|address| route_origin(address).unwrap())
            .collect()
    }

    #[test]
    fn linking_writes_a_link_and_keeps_the_rest() {
        let text = "# My node\n[server]\nlisten = \"127.0.0.1:8484\" # here\n\n[central]\nurl = \"https://old.example\"\ntoken = { file = \"t\" }\n";
        let linked = with_link(
            text,
            "desktop",
            &origins(&["https://desktop.example", "http://127.0.0.1:8485"]),
        )
        .unwrap();
        assert!(linked.contains("# My node"));
        assert!(linked.contains("listen = \"127.0.0.1:8484\" # here"));
        assert!(linked.contains("[links.desktop]"), "{linked}");
        assert!(
            linked.contains("routes = [\"https://desktop.example\", \"http://127.0.0.1:8485\"]"),
            "{linked}"
        );
        assert!(linked.contains("token = { stored = \"desktop\" }"));
        // The central stays beside the new link, until a link of its name replaces it.
        assert!(linked.contains("old.example"));
        let replaced = with_link(&linked, "central", &origins(&["https://new.example"])).unwrap();
        assert!(!replaced.contains("old.example"), "{replaced}");
        assert!(replaced.contains("[links.central]"), "{replaced}");
        assert!(replaced.contains("[links.desktop]"), "{replaced}");
    }

    #[test]
    fn the_central_table_becomes_a_link_to_get_a_second_route() {
        let text =
            "[central]\nurl = \"https://central.example\"\ntoken = { stored = \"central\" }\n";
        let routed = with_routes(
            text,
            "central",
            &origins(&["https://central.example", "http://localhost:8485"]),
        )
        .unwrap();
        assert!(!routed.contains("[central]"), "{routed}");
        assert!(routed.contains("[links.central]"), "{routed}");
        assert!(
            routed.contains("routes = [\"https://central.example\", \"http://localhost:8485\"]"),
            "{routed}"
        );
        assert!(
            routed.contains("token = { stored = \"central\" }"),
            "{routed}"
        );
    }
}
