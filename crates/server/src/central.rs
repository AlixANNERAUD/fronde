//! The node's side of `fronde-central` (ADR 0023). `fronde link` pairs the node once, and
//! [`run`] keeps a WebSocket open to the central. The binary messages of that WebSocket carry
//! one HTTP/2 connection, on which the node is the server: the central sends the requests of
//! the owner's browser, and the node answers them with its chat, as on loopback.

use anyhow::{Context as _, bail};
use axum::Router;
use bytes::Bytes;
use fronde_hub::config::{CENTRAL_TOKEN, Config, Secret};
use fronde_hub::origin::Origin;
use fronde_protocol::node::{
    CONNECT_PATH, NODE_PROTOCOL, NODE_PROTOCOL_HEADER, PAIR_PATH, PairRequest, PairResponse,
};
use futures::{SinkExt as _, StreamExt as _, future::ready};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use secrecy::{ExposeSecret as _, SecretString};
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_util::io::{CopyToBytes, SinkWriter, StreamReader};
use url::Url;
use zeroize::Zeroizing;

/// Where the node keeps its identifier in `kv`.
const NODE_ID_SCOPE: &str = "central";
const NODE_ID_KEY: &str = "node_id";

/// Keep the central token out of the stored secrets that sources can read.
const CENTRAL_SECRET_SCOPE: &str = "central";

/// How often the node pings the central, and how long it waits for the answer before it
/// closes the connection and connects again.
const PING: Duration = Duration::from_secs(20);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

/// The first and the longest wait before the node connects again.
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);

/// The node's identifier for the central: a UUID made once and kept in `fronde.db`.
async fn node_id(db: &fronde_db::DatabaseConnection) -> anyhow::Result<String> {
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

/// `fronde link`: pairs this node with the central at `url` with the one-time `code`, stores
/// the token it gets as the stored secret `central`, and writes `[central]` into the
/// configuration file at `path`. The node must be stopped while pairing.
pub async fn link(
    path: &Path,
    url: &str,
    code: &str,
    name: Option<String>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let config = fronde_hub::config::load(path)?;
    let url = Url::parse(url).with_context(|| format!("{url:?} is not an address"))?;
    let origin = Origin::parse(url.as_str())
        .context("give the central's address with no path, such as https://central.example")?;
    if !origin.carries_credentials() {
        bail!("use HTTPS unless the central is on loopback");
    }
    let origin = origin.to_string();
    if config.web.is_none() {
        bail!(
            "{} has no [web]: the central shows this node's chat, so add [web] first",
            path.display()
        );
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let text = with_central(&text, &origin)?;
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
        code: code.to_owned(),
        node_id: node_id(&db).await?,
        name: name.unwrap_or_else(host_name),
        platform: std::env::consts::OS.to_owned(),
    };
    let response = pair_client
        .post(url.join(PAIR_PATH)?)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(serde_json::to_vec(&request)?)
        .send()
        .await
        .with_context(|| format!("cannot reach the central at {origin}"))?;
    let status = response.status();
    let body: Zeroizing<Vec<u8>> = Zeroizing::new(response.bytes().await?.into());
    if !status.is_success() {
        bail!(
            "the central refused the pairing ({status}): {}",
            String::from_utf8_lossy(&body).trim()
        );
    }
    let PairResponse { token } =
        serde_json::from_slice(&body).context("the central's answer is not a node token")?;
    let token = SecretString::from(token);
    fronde_db::secrets::store(
        &db,
        &backends,
        CENTRAL_SECRET_SCOPE,
        CENTRAL_TOKEN,
        &origin,
        &token,
    )
    .await?;
    db.close().await?;
    crate::config_edit::write_atomic(path, &text, mode)
        .with_context(|| format!("cannot write {}", path.display()))?;
    writeln!(
        out,
        "linked {} to {origin}; start `fronde serve` to connect",
        request.name
    )?;
    Ok(())
}

/// The configuration `text` with `[central]` naming `origin` and the stored token, the rest
/// kept as written.
fn with_central(text: &str, origin: &str) -> anyhow::Result<String> {
    let mut document: toml_edit::DocumentMut = text
        .parse()
        .context("cannot read the configuration as TOML")?;
    let mut table = toml_edit::Table::new();
    table["url"] = toml_edit::value(origin);
    let mut token = toml_edit::InlineTable::new();
    token.insert("stored", CENTRAL_TOKEN.into());
    table["token"] = toml_edit::value(token);
    document["central"] = toml_edit::Item::Table(table);
    Ok(document.to_string())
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

/// The machine's name, as the central shows it when `fronde link` gets no `--name`.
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

/// The node token of `[central]`: a file or a variable as any secret, or the stored secret,
/// which must be stored for the central's origin.
pub(crate) async fn token(
    config: &Config,
    db: &fronde_db::DatabaseConnection,
    key: Option<&fronde_db::master_key::MasterKey>,
) -> anyhow::Result<Option<(Url, SecretString)>> {
    let Some(central) = &config.central else {
        return Ok(None);
    };
    let token = match &central.token {
        Secret::Stored { stored } => {
            let origin = Origin::parse(central.url.as_str())?.to_string();
            let relink = format!(
                "link the node again: `fronde link {origin} --code <a new code> --config <your \
                 fronde.toml>`"
            );
            let sealed = fronde_db::secrets::load_sealed(db, CENTRAL_SECRET_SCOPE).await?;
            let Some(sealed) = sealed.into_iter().find(|sealed| &sealed.name == stored) else {
                bail!("[central] token: no secret named {stored} is stored; {relink}");
            };
            if sealed.origin != origin {
                bail!(
                    "[central] token: the stored secret {stored} is for {}, not {origin}; \
                     {relink}",
                    sealed.origin
                );
            }
            let key = key.context("no master key opens the stored secrets")?;
            sealed.open(key)?
        }
        secret => secret.resolve().context("[central] token")?,
    };
    Ok(Some((central.url.clone(), token)))
}

/// Why a connection to the central ended.
enum Ended {
    /// The central refused the node token. The node must pair again.
    Refused(String),
    /// The central rejected the request. Retry at the longest interval.
    BadRequest(String),
    /// The network or the central failed: the node tries again.
    Failed(anyhow::Error),
    /// The connection was open, then closed.
    Closed,
}

/// Keeps a connection to the central at `url` open, and serves `router` on it, until the
/// central refuses the node token. Retry a bad request after 30 seconds. For other failures,
/// the wait grows from 1 to 30 seconds.
pub(crate) async fn run(url: Url, token: Arc<SecretString>, router: Router) {
    let mut wait = FIRST_RETRY;
    loop {
        match connect_and_serve(&url, &token, router.clone()).await {
            Ended::Refused(why) => {
                tracing::error!("the central {url} refused this node: {why}");
                return;
            }
            Ended::BadRequest(why) => {
                wait = LAST_RETRY;
                tracing::warn!(
                    "the central {url} rejected the connection: {why}; trying again in {}s",
                    wait.as_secs()
                );
            }
            Ended::Failed(error) => {
                tracing::warn!(
                    "cannot reach the central {url}: {error:#}; trying again in {}s",
                    wait.as_secs()
                );
            }
            Ended::Closed => {
                tracing::info!("the connection to the central {url} closed");
                wait = FIRST_RETRY;
            }
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LAST_RETRY);
    }
}

async fn connect_and_serve(url: &Url, token: &SecretString, router: Router) -> Ended {
    let socket = match connect(url, token).await {
        Ok(socket) => socket,
        Err(ended) => return ended,
    };
    tracing::info!("connected to the central {url}");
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
        tracing::debug!("the connection to the central ended: {error}");
    }
    Ended::Closed
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Opens the WebSocket to the central's `GET /node/ws`, with the node token and this
/// protocol version.
async fn connect(url: &Url, token: &SecretString) -> Result<Socket, Ended> {
    let mut address = url
        .join(CONNECT_PATH)
        .map_err(|e| Ended::Failed(e.into()))?;
    let scheme = if address.scheme() == "https" {
        "wss"
    } else {
        "ws"
    };
    address
        .set_scheme(scheme)
        .map_err(|()| Ended::Failed(anyhow::anyhow!("cannot make a WebSocket address")))?;
    let mut request = address
        .as_str()
        .into_client_request()
        .map_err(|e| Ended::Failed(e.into()))?;
    let mut bearer = axum::http::HeaderValue::try_from(format!("Bearer {}", token.expose_secret()))
        .map_err(|_| Ended::Failed(anyhow::anyhow!("the node token is not valid in a header")))?;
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
        .map_err(|error| Ended::Failed(error.into()))?;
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
                Err(Ended::Refused(why))
            } else {
                Err(Ended::BadRequest(why))
            }
        }
        Err(error) => Err(Ended::Failed(error.into())),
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
        let link = tokio::spawn(run(
            url,
            Arc::new(SecretString::from("a node token")),
            Router::new(),
        ));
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

    #[test]
    fn linking_writes_the_central_and_keeps_the_rest() {
        let text = "# My node\n[server]\nlisten = \"127.0.0.1:8484\" # here\n\n[central]\nurl = \"https://old.example\"\ntoken = { file = \"t\" }\n";
        let linked = with_central(text, "https://central.example").unwrap();
        assert!(linked.contains("# My node"));
        assert!(linked.contains("listen = \"127.0.0.1:8484\" # here"));
        assert!(linked.contains("url = \"https://central.example\""));
        assert!(linked.contains("token = { stored = \"central\" }"));
        assert!(!linked.contains("old.example"));
    }
}
