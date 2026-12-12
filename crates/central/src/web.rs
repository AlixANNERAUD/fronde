//! The central's own pages under `/central/`, the node endpoints under `/node/`, and the
//! sign-in cookie. Without `node_domain`, every other path goes to the person's node
//! ([`crate::relay`]). With it, each node has an origin of its own ([`crate::node_origins`]).

use crate::pages::{self, NodeRow};
use crate::{node_origins, nodes, oidc, people, relay, sessions};
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Json, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware;
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Router};
use fronde_entity::central::people::Model as Person;
use fronde_link::pairing::Attempts;
use fronde_link::registry::Registry;
pub(crate) use fronde_link::relay::cookies;
use fronde_protocol::node::{CONNECT_PATH, PAIR_PATH, PairRequest};
use hmac::{Hmac, KeyInit, Mac};
use percent_encoding::percent_decode_str;
use sea_orm::DatabaseConnection;
use serde::Deserialize;
use sha2::Sha256;
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, broadcast};
use zeroize::Zeroizing;

/// The cookie of a signed-in browser: `<name>.<HMAC>`.
pub(crate) const COOKIE: &str = "fronde_central";
/// The name of that cookie with `node_domain`. `__Host-` keeps the pages of the nodes, which are
/// on subdomains, from setting it.
pub(crate) const HOST_COOKIE: &str = "__Host-fronde_central";
/// The cookie that names the node a browser shows.
pub(crate) const NODE_COOKIE: &str = "fronde_node";
/// How long a sign-in cookie lasts without a visit; each visit starts it again.
pub(crate) const COOKIE_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long the node cookie lasts.
const NODE_COOKIE_LIFETIME: Duration = Duration::from_secs(365 * 24 * 60 * 60);
/// How long a wrong password waits before its answer.
const FAILURE_DELAY: Duration = Duration::from_secs(1);

/// The central's state, shared by every request.
pub struct Central {
    pub(crate) db: DatabaseConnection,
    pub(crate) links: Arc<Registry>,
    /// Served behind https: the cookies are `Secure`, and only https pages are the central's.
    pub(crate) secure_cookie: bool,
    /// `[server] node_domain`: each node has an origin of its own under it.
    pub(crate) node_domain: Option<String>,
    pub(crate) oidc: Option<oidc::Oidc>,
    pub(crate) signed_out: broadcast::Sender<String>,
    /// Held while one password is checked, and through the wait after a wrong one: all clients
    /// together get about one guess per [`FAILURE_DELAY`].
    attempt: Arc<Mutex<()>>,
    /// The same for pairing codes, apart, so that guessing codes does not block signing in.
    pairing: Attempts,
}

impl Central {
    pub fn new(db: DatabaseConnection, secure_cookie: bool) -> Self {
        Self {
            links: Arc::new(Registry::new(
                Arc::new(nodes::NodeStore(db.clone())),
                "central",
            )),
            db,
            secure_cookie,
            node_domain: None,
            oidc: None,
            signed_out: broadcast::channel(16).0,
            attempt: Arc::default(),
            pairing: Attempts::default(),
        }
    }

    /// Gives each node the origin `<node id>.<domain>`. `domain` comes from
    /// [`crate::config::node_domain`], and the central is served over https.
    pub fn with_node_domain(mut self, domain: String) -> Self {
        self.node_domain = Some(domain);
        self
    }

    fn sign_in_cookie_name(&self) -> &'static str {
        match self.node_domain {
            Some(_) => HOST_COOKIE,
            None => COOKIE,
        }
    }

    /// The person signed in with `headers`' cookie, if any.
    pub(crate) async fn signed_in(&self, headers: &HeaderMap) -> Option<Person> {
        for value in cookies(headers, self.sign_in_cookie_name()) {
            let Some((name, _)) = value.split_once('.') else {
                continue;
            };
            let person = match people::find(&self.db, name).await {
                Ok(Some(person)) => person,
                Ok(None) => continue,
                Err(error) => {
                    tracing::error!("cannot read a person: {error:#}");
                    return None;
                }
            };
            if cookie_value(&person)
                .as_bytes()
                .ct_eq(value.as_bytes())
                .into()
            {
                return Some(person);
            }
        }
        None
    }

    /// The `Set-Cookie` header that signs `person` in, for [`COOKIE_LIFETIME`] from now.
    pub(crate) fn sign_in_cookie(&self, person: &Person) -> HeaderValue {
        self.cookie(
            self.sign_in_cookie_name(),
            &cookie_value(person),
            COOKIE_LIFETIME,
        )
    }

    pub(crate) fn cookie(&self, name: &str, value: &str, lifetime: Duration) -> HeaderValue {
        let secure = if self.secure_cookie { "; Secure" } else { "" };
        let cookie = format!(
            "{name}={value}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{secure}",
            lifetime.as_secs()
        );
        HeaderValue::from_str(&cookie).expect("cookie values are ASCII")
    }

    /// Checks `password` for the person `name`, one attempt at a time; a wrong one waits
    /// [`FAILURE_DELAY`]. `None` when another attempt is being checked.
    async fn check_password(
        &self,
        name: &str,
        password: Zeroizing<String>,
    ) -> Option<Option<Person>> {
        let Ok(attempt) = self.attempt.clone().try_lock_owned() else {
            return None;
        };
        let db = self.db.clone();
        let name = name.to_owned();
        // Keep the check and its delay running if the client hangs up.
        let check = tokio::spawn(async move {
            let _attempt = attempt;
            let person = match people::find(&db, &name).await {
                Ok(person) => person,
                Err(error) => {
                    tracing::error!("cannot read a person: {error:#}");
                    None
                }
            };
            if password.len() <= people::MAX_PASSWORD
                && people::verify(person.as_ref(), password).await
            {
                return person;
            }
            tokio::time::sleep(FAILURE_DELAY).await;
            None
        });
        Some(check.await.unwrap_or_else(|error| {
            tracing::error!("the sign-in check stopped: {error}");
            None
        }))
    }
}

/// The sign-in cookie's value for `person`: their name and the HMAC-SHA256 of it, keyed with
/// their password hash. A new password makes a new hash, which signs out every browser.
pub(crate) fn cookie_value(person: &Person) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(person.password_hash.as_bytes())
        .expect("HMAC takes keys of any length");
    mac.update(b"fronde central sign-in v1\0");
    mac.update(person.name.as_bytes());
    format!(
        "{}.{}",
        person.name,
        crate::hex(&mac.finalize().into_bytes())
    )
}

/// True when `Origin` names the host the request was sent to, over https when `https`.
/// Browsers send `Origin` with every form they post, so a form without one is not from a page
/// of the central.
pub(crate) fn same_origin(headers: &HeaderMap, https: bool) -> bool {
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let origin = header(header::ORIGIN).and_then(|o| o.split_once("://"));
    match (origin, header(header::HOST)) {
        (Some((scheme, origin)), Some(host)) => {
            origin.eq_ignore_ascii_case(host) && (!https || scheme.eq_ignore_ascii_case("https"))
        }
        _ => false,
    }
}

/// The central's routes. Without `node_domain`, every path that is not the central's goes to the
/// person's node.
pub fn router(central: Arc<Central>) -> Router {
    let isolated = central.node_domain.is_some();
    let router = Router::new()
        .route("/central", get(|| async { Redirect::to("/central/") }))
        .route("/central/", get(home))
        .route("/central/sign-in", get(sign_in_page).post(sign_in))
        // Even when disabled, these paths must never relay a callback to a node.
        .route(oidc::START, post(oidc::start))
        .route(oidc::CALLBACK, get(oidc::callback))
        .route(
            "/sign-in",
            get(|| async { Redirect::to("/central/sign-in") }),
        )
        .route("/central/sign-out", post(sign_out))
        .route("/central/open", post(open_node))
        .route("/central/remove", post(remove_node))
        .route("/central/pair", post(pairing_code))
        .route("/central/password", post(change_password))
        .route(PAIR_PATH, post(pair))
        .route(CONNECT_PATH, get(connect));
    let router = if isolated {
        router
            .fallback(node_origins::central_fallback)
            .with_state(central.clone())
            .layer(middleware::from_fn_with_state(
                central.clone(),
                node_origins::by_host,
            ))
    } else {
        router
            .fallback(relay::relay)
            .with_state(central.clone())
            // The node's service worker answers `/` and `/sign-in` from its cache, which hides
            // the central's redirects and pages. Without it, each page load reaches the central.
            .layer(middleware::from_fn(refuse_service_worker))
    };
    router.layer(middleware::map_response(security_headers))
}

/// Prevent the node's service worker from hiding the central's pages, including encoded paths.
async fn refuse_service_worker(
    request: axum::extract::Request,
    next: middleware::Next,
) -> Response {
    let path = percent_decode_str(request.uri().path()).decode_utf8_lossy();
    // The node's file server ignores empty and `.` segments, so `//sw.js` names `sw.js` too.
    let file: Vec<&str> = path
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if file.join("/").eq_ignore_ascii_case("sw.js") {
        return StatusCode::NOT_FOUND.into_response();
    }
    next.run(request).await
}

/// `GET /node/ws`: a node with a known token and this protocol version connects.
async fn connect(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    central.links.clone().accept(&headers, upgrade).await
}

/// No page may be framed by another site, sniffed into another type, or leak its address.
async fn security_headers(uri: Uri, mut response: Response) -> Response {
    let headers = response.headers_mut();
    // Added beside a node's own policy, such as the sandbox of a file: the browser applies both.
    headers.append(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // A code must not leak via the cache or even a same-origin referrer on any return path.
    let referrer = if matches!(uri.path(), oidc::START | oidc::CALLBACK) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        "no-referrer"
    } else {
        "same-origin"
    };
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static(referrer));
    response
}

fn to_sign_in() -> Response {
    Redirect::to("/central/sign-in").into_response()
}

pub(crate) fn internal(error: anyhow::Error) -> Response {
    tracing::error!("{error:#}");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Html(pages::message(pages::UNAVAILABLE)),
    )
        .into_response()
}

/// The person's page: their nodes, a button to add one, and the password form.
async fn home(State(central): State<Arc<Central>>, headers: HeaderMap) -> Response {
    let Some(person) = central.signed_in(&headers).await else {
        return to_sign_in();
    };
    home_with(&central, &person, &headers, None).await
}

async fn home_with(
    central: &Central,
    person: &Person,
    headers: &HeaderMap,
    notice: Option<&str>,
) -> Response {
    let nodes = match nodes::of(&central.db, &person.name).await {
        Ok(nodes) => nodes,
        Err(error) => return internal(error),
    };
    // With origins of their own, the browser shows the node of each tab.
    let chosen = relay::chosen(&nodes, headers)
        .filter(|_| central.node_domain.is_none())
        .map(|node| node.id.clone());
    let mut rows = Vec::with_capacity(nodes.len());
    for node in &nodes {
        rows.push(NodeRow {
            connected: central
                .links
                .connection(&nodes::registered(node))
                .await
                .is_some(),
            shown: chosen.as_deref() == Some(node.id.as_str()),
            node,
        });
    }
    let mut response = (
        [(header::CACHE_CONTROL, "no-store")],
        Html(pages::home(&person.name, &rows, notice)),
    )
        .into_response();
    response
        .headers_mut()
        .append(header::SET_COOKIE, central.sign_in_cookie(person));
    response
}

#[derive(Deserialize)]
struct SignInQuery {
    error: Option<u8>,
}

async fn sign_in_page(
    State(central): State<Arc<Central>>,
    axum::extract::Query(query): axum::extract::Query<SignInQuery>,
) -> Html<String> {
    let error = match query.error {
        Some(1) => Some("Nom ou mot de passe incorrect."),
        Some(2) => Some("Une autre connexion est en cours de vérification ; réessaie."),
        Some(3) => Some("Connexion impossible. Réessaie ou utilise ton mot de passe."),
        _ => None,
    };
    Html(pages::sign_in(error, central.oidc.is_some()))
}

#[derive(Deserialize)]
struct SignInForm {
    name: String,
    password: Zeroizing<String>,
}

async fn sign_in(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    Form(form): Form<SignInForm>,
) -> Response {
    // Another site's form must not try passwords from its visitors' browsers.
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match central.check_password(&form.name, form.password).await {
        None => Redirect::to("/central/sign-in?error=2").into_response(),
        Some(None) => Redirect::to("/central/sign-in?error=1").into_response(),
        Some(Some(person)) => {
            let response = (
                [(header::SET_COOKIE, central.sign_in_cookie(&person))],
                Redirect::to("/"),
            )
                .into_response();
            oidc::cancel(&central, &headers, response).await
        }
    }
}

async fn sign_out(State(central): State<Arc<Central>>, headers: HeaderMap) -> Response {
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(person) = central.signed_in(&headers).await {
        // Before the event: a socket that connects again must not find a session.
        if let Err(error) = sessions::end_all(&central.db, &person.name).await {
            return internal(error);
        }
        let _ = central.signed_out.send(person.name);
    }
    let cookie = central.cookie(central.sign_in_cookie_name(), "", Duration::ZERO);
    let response = ([(header::SET_COOKIE, cookie)], to_sign_in()).into_response();
    oidc::cancel(&central, &headers, response).await
}

#[derive(Deserialize)]
struct NodeForm {
    node: String,
}

/// Shows the node of the form: from now on in this browser, or on the node's own origin.
async fn open_node(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    Form(form): Form<NodeForm>,
) -> Response {
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(person) = central.signed_in(&headers).await else {
        return to_sign_in();
    };
    let owned = match nodes::of(&central.db, &person.name).await {
        Ok(nodes) => nodes.iter().any(|node| node.id == form.node),
        Err(error) => return internal(error),
    };
    let Some(domain) = &central.node_domain else {
        if !owned {
            return Redirect::to("/central/").into_response();
        }
        let cookie = central.cookie(NODE_COOKIE, &form.node, NODE_COOKIE_LIFETIME);
        return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
    };
    // The same answer for a node of another person and for no node at all. The identifier
    // becomes a host name: only the canonical form, whatever the database holds.
    if !owned || !node_origins::is_node_id(&form.node) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match sessions::hand_over(&central.db, &person, &form.node).await {
        Ok(token) => {
            let address = node_origins::enter_address(domain, &headers, &form.node, &token);
            (
                [(header::CACHE_CONTROL, "no-store")],
                Redirect::to(&address),
            )
                .into_response()
        }
        Err(error) => internal(error),
    }
}

/// Removes the node of the form: its token stops working and its connection closes.
async fn remove_node(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    Form(form): Form<NodeForm>,
) -> Response {
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(person) = central.signed_in(&headers).await else {
        return to_sign_in();
    };
    match nodes::remove(&central.db, &person.name, &form.node).await {
        Ok(true) => {
            central.links.disconnect_removed(&form.node).await;
            Redirect::to("/central/").into_response()
        }
        Ok(false) => Redirect::to("/central/").into_response(),
        Err(error) => internal(error),
    }
}

/// Makes a pairing code and shows it with the command that uses it.
async fn pairing_code(State(central): State<Arc<Central>>, headers: HeaderMap) -> Response {
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(person) = central.signed_in(&headers).await else {
        return to_sign_in();
    };
    let code = match nodes::new_code(&central.db, &person.name).await {
        Ok(code) => code,
        Err(error) => return internal(error),
    };
    let host = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .unwrap_or("central.example");
    let scheme = if central.secure_cookie {
        "https"
    } else {
        "http"
    };
    (
        [(header::CACHE_CONTROL, "no-store")],
        Html(pages::pairing_code(&code, &format!("{scheme}://{host}"))),
    )
        .into_response()
}

#[derive(Deserialize)]
struct PasswordForm {
    current: Zeroizing<String>,
    new: Zeroizing<String>,
    again: Zeroizing<String>,
}

/// Changes the person's password. Their other browsers are signed out; this one gets a new
/// cookie.
async fn change_password(
    State(central): State<Arc<Central>>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Response {
    if !same_origin(&headers, central.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(person) = central.signed_in(&headers).await else {
        return to_sign_in();
    };
    if *form.new != *form.again {
        return home_with(
            &central,
            &person,
            &headers,
            Some("Les deux nouveaux mots de passe sont différents."),
        )
        .await;
    }
    if form.new.chars().count() < people::MIN_PASSWORD || form.new.len() > people::MAX_PASSWORD {
        let notice = format!(
            "Le nouveau mot de passe doit avoir au moins {} caractères.",
            people::MIN_PASSWORD
        );
        return home_with(&central, &person, &headers, Some(&notice)).await;
    }
    match central.check_password(&person.name, form.current).await {
        None => {
            home_with(
                &central,
                &person,
                &headers,
                Some("Une autre connexion est en cours de vérification ; réessaie."),
            )
            .await
        }
        Some(None) => {
            home_with(
                &central,
                &person,
                &headers,
                Some("Le mot de passe actuel est incorrect."),
            )
            .await
        }
        Some(Some(_)) => {
            if let Err(error) = people::set_password(&central.db, &person.name, &form.new).await {
                return internal(error);
            }
            let _ = central.signed_out.send(person.name.clone());
            match people::find(&central.db, &person.name).await {
                // `home_with` sets the new cookie.
                Ok(Some(person)) => {
                    home_with(
                        &central,
                        &person,
                        &headers,
                        Some("Mot de passe changé. Tes autres navigateurs sont déconnectés."),
                    )
                    .await
                }
                Ok(None) => to_sign_in(),
                Err(error) => internal(error),
            }
        }
    }
}

/// `POST /node/pair`: a node uses a pairing code and gets its token.
async fn pair(State(central): State<Arc<Central>>, Json(request): Json<PairRequest>) -> Response {
    let Some(attempt) = central.pairing.begin() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            "another pairing attempt is being checked; try again",
        )
            .into_response();
    };
    match nodes::pair(&central.db, &request).await {
        Ok(Ok(response)) => {
            if let Err(error) = central.links.disconnect_revoked(&request.node_id).await {
                tracing::warn!("cannot close a replaced node's connection: {error:#}");
            }
            ([(header::CACHE_CONTROL, "no-store")], Json(response)).into_response()
        }
        Ok(Err(refusal)) => {
            if refusal == nodes::Refusal::Code {
                attempt.failed().await;
            }
            (StatusCode::FORBIDDEN, refusal.to_string()).into_response()
        }
        Err(error) => {
            tracing::error!("cannot pair a node: {error:#}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the central cannot pair now; try again later",
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, hash: &str) -> Person {
        Person {
            name: name.into(),
            password_hash: hash.into(),
            created_at: chrono::Utc::now(),
        }
    }

    /// A cookie holds for one person and one password hash only.
    #[test]
    fn a_cookie_holds_for_one_person_and_hash() {
        let value = cookie_value(&person("maman", "hash one"));
        assert!(value.starts_with("maman."));
        assert_ne!(value, cookie_value(&person("maman", "hash two")));
        assert_ne!(
            value.split_once('.').unwrap().1,
            cookie_value(&person("papa", "hash one"))
                .split_once('.')
                .unwrap()
                .1
        );
    }

    #[test]
    fn cookies_are_read_by_name() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("a=1; fronde_central=x.y; fronde_node=n"),
        );
        assert_eq!(cookies(&headers, COOKIE).collect::<Vec<_>>(), ["x.y"]);
        assert_eq!(cookies(&headers, NODE_COOKIE).collect::<Vec<_>>(), ["n"]);
    }
}
