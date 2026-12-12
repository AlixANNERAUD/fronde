//! The chat's web side: the user signs in with `[web] password`, or not at all with
//! `[web] auth = "none"` on a loopback address, and the web interface's files.

use crate::ws;
use axum::extract::{Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Form, Json, Router};
use fronde_agent::threads::Threads;
pub use fronde_link::relay::same_origin;
use fronde_requests::Requests;
use hmac::{Hmac, KeyInit, Mac};
use secrecy::zeroize::{Zeroize, Zeroizing};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, watch};
use tower_http::services::ServeDir;

/// The cookie of a signed-in browser.
pub(crate) const COOKIE: &str = "fronde_session";
/// How long the cookie lasts without a signed-in page; each one starts it again.
const COOKIE_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a wrong password waits before its answer.
const FAILURE_DELAY: Duration = Duration::from_secs(1);
/// Asset names carry a hash of their content: a changed asset gets a new name.
const CACHE_FOREVER: HeaderValue = HeaderValue::from_static("public, max-age=31536000, immutable");

fn not_built(site_root: &Path) -> String {
    format!(
        "Interface non construite dans FRONDE_SITE_ROOT={} : lance `mise run interface-build` ou modifie `FRONDE_SITE_ROOT`.",
        site_root.display()
    )
}

pub struct Web {
    pub threads: Arc<Threads>,
    pub requests: Arc<Requests>,
    /// `[data] user`, the name a closed card gives to who answered it.
    pub owner: String,
    /// `None` with `[web] auth = "none"`: whoever reaches the server is the user.
    pub sign_in: Option<Arc<SignIn>>,
    /// Served behind https: the cookie is `Secure`, and only https pages are Fronde's.
    pub secure_cookie: bool,
    /// `[web] mode = "simple"`: the page shows one conversation and its cards.
    pub simple: bool,
    /// `[web] attachment_size`: the most bytes one file sent with a message may have.
    pub attachment_size: u64,
    pub database: fronde_db::DatabaseConnection,
    /// The node's one secret store: what the page stores or removes goes through it.
    pub secrets: Arc<fronde_db::secret_store::SecretStore>,
    /// The settings page's accounts, schedules and password.
    pub settings: Arc<crate::settings::Settings>,
    /// Signalled at each sign-out: every socket closes, and reconnects only with the cookie.
    pub signed_out: watch::Sender<()>,
    /// Served to a central or another node, which signed the owner in (ADR 0023, ADR 0025): no
    /// sign-in here, and the pages' host is theirs.
    pub relayed: bool,
}

/// What signs a browser in. Its cookie holds the HMAC-SHA256 of the password under a key
/// derived from `server.token`: nothing is stored, and a new password or a new token makes
/// another value, which signs every browser out.
pub struct SignIn {
    key: Zeroizing<[u8; 32]>,
    /// A new password changes it.
    cookie: RwLock<String>,
    /// Held while one attempt is checked, and through the wait after a wrong one: all clients
    /// together get about one guess per [`FAILURE_DELAY`].
    attempt: Arc<Mutex<()>>,
}

impl SignIn {
    /// Reads the password once: only the cookie's value is kept.
    pub fn new(password: &SecretString, token: &SecretString) -> Self {
        let key = Zeroizing::new(keyed(
            token.expose_secret().as_bytes(),
            b"fronde sign-in cookie v1",
        ));
        let cookie = hex(&keyed(key.as_slice(), password.expose_secret().as_bytes()));
        Self {
            key,
            cookie: RwLock::new(cookie),
            attempt: Arc::default(),
        }
    }

    /// The cookie of the current password.
    fn cookie(&self) -> String {
        self.cookie
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The password is `password` from now on: every cookie of the old one stops working.
    pub(crate) fn change(&self, password: &str) {
        let cookie = hex(&keyed(self.key.as_slice(), password.as_bytes()));
        *self.cookie.write().unwrap_or_else(PoisonError::into_inner) = cookie;
    }

    /// Whether `typed` is the password, one attempt at a time: a wrong one holds the check for
    /// [`FAILURE_DELAY`].
    pub(crate) async fn check(&self, typed: Zeroizing<String>) -> Checked {
        // Refused rather than queued: a queue would let one client hold many guesses ready.
        let Ok(attempt) = self.attempt.clone().try_lock_owned() else {
            return Checked::Busy;
        };
        let right = self.opens(&typed);
        drop(typed);
        if right {
            return Checked::Right;
        }
        // In a task of its own: a client that hangs up drops this handler, not the wait.
        let wait = tokio::spawn(async move {
            tokio::time::sleep(FAILURE_DELAY).await;
            drop(attempt);
        });
        if let Err(error) = wait.await {
            tracing::error!("the wait after a wrong password failed: {error}");
        }
        Checked::Wrong
    }

    /// The cookie's value now, for a page that this process shows to the owner
    /// ([`crate::node::Session`]).
    pub(crate) fn session_value(&self) -> SecretString {
        SecretString::from(self.cookie())
    }

    /// Whether `typed` is the password.
    fn opens(&self, typed: &str) -> bool {
        self.accepts(&hex(&keyed(self.key.as_slice(), typed.as_bytes())))
    }

    /// Whether `value` is the cookie's, compared in constant time: neither the content nor the
    /// length of a password leaks through timing.
    fn accepts(&self, value: &str) -> bool {
        self.cookie().as_bytes().ct_eq(value.as_bytes()).into()
    }
}

/// What [`SignIn::check`] found.
pub(crate) enum Checked {
    Right,
    Wrong,
    /// Another attempt is being checked.
    Busy,
}

/// The HMAC-SHA256 of `data` under `key`.
pub(crate) fn keyed(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac =
        <Hmac<Sha256> as KeyInit>::new_from_slice(key).expect("HMAC takes keys of any length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Web {
    /// Whether a request with `headers` is the user's: any with `auth = "none"`, else one with
    /// the cookie.
    pub fn signed_in(&self, headers: &HeaderMap) -> bool {
        let Some(sign_in) = &self.sign_in else {
            return true;
        };
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| name == COOKIE && sign_in.accepts(value))
    }

    /// Starts the cookie's lifetime again, on the answer to a request with `headers` that is
    /// still signed in: one that crossed a password change does not get the new cookie.
    pub fn renew(&self, headers: &HeaderMap, response: &mut Response) {
        if self.signed_in(headers) {
            self.sign_cookie(response);
        }
    }

    /// Sets the cookie of the current password.
    pub(crate) fn sign_cookie(&self, response: &mut Response) {
        if let Some(sign_in) = &self.sign_in {
            response.headers_mut().append(
                header::SET_COOKIE,
                self.cookie(&sign_in.cookie(), COOKIE_LIFETIME),
            );
        }
    }

    /// The `Set-Cookie` header that keeps `value` for `lifetime`.
    fn cookie(&self, value: &str, lifetime: Duration) -> HeaderValue {
        let secure = if self.secure_cookie { "; Secure" } else { "" };
        let cookie = format!(
            "{COOKIE}={value}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}{secure}",
            lifetime.as_secs()
        );
        HeaderValue::from_str(&cookie).expect("a hexadecimal value and ASCII attributes")
    }
}

/// `site_root` holds a built interface: `index.html`, its single page, `assets/`, and beside
/// them the files a progressive web app needs (service worker, manifest, icons).
pub(crate) fn router(
    web: Web,
    site_root: &Path,
    browser: Arc<crate::browser::Browser>,
    machines: Arc<crate::peers::Machines>,
) -> Router {
    let site = Arc::new(site_root.to_path_buf());
    let index = site.join("index.html");
    if !index.is_file() {
        tracing::warn!(
            "{} is missing (FRONDE_SITE_ROOT={}): run `mise run interface-build` or update FRONDE_SITE_ROOT",
            index.display(),
            site.display()
        );
    }
    let page = move || {
        let site = site.clone();
        async move { serve_index(&site).await }
    };
    let assets = Router::new()
        .nest_service("/assets", static_files(&site_root.join("assets")))
        .route_layer(middleware::map_response(cache_forever));
    let web = Arc::new(web);
    let signed_in =
        get(page.clone()).route_layer(middleware::from_fn_with_state(web.clone(), require_sign_in));
    let services = get(list_services)
        .route_layer(middleware::from_fn_with_state(web.clone(), require_sign_in));
    // The last layer is outermost: another site's request is refused before its sign-in.
    let settings = crate::settings::routes()
        // A new password ends the sessions of the machines.
        .layer(Extension(machines.clone()))
        .route_layer(middleware::from_fn_with_state(web.clone(), require_sign_in))
        .route_layer(middleware::from_fn_with_state(
            web.clone(),
            require_same_origin,
        ));
    let sign_out = post(sign_out).layer(Extension(machines.clone()));
    crate::browser::admin_routes(browser)
        .merge(crate::peers::routes(machines))
        .route("/", signed_in.clone())
        .route("/settings", signed_in.clone())
        .route("/t/{id}", signed_in.clone())
        .route("/threads", signed_in.clone())
        .route("/new", signed_in.clone())
        .route("/connections", signed_in)
        .route("/sign-in", get(page))
        // The forms post under `/auth`, apart from the pages, so that in development Vite serves
        // the pages and passes only these to the server (interface/vite.config.ts).
        .route("/auth/sign-in", post(sign_in))
        .route("/auth/sign-out", sign_out)
        .route("/auth/services", services)
        .route("/ws", get(ws::upgrade).connect(ws::upgrade))
        .merge(crate::attachments::routes())
        .merge(crate::files::routes())
        .merge(crate::projects::routes())
        .merge(settings)
        .with_state(web.clone())
        .merge(assets)
        .fallback_service(static_files(site_root))
        .layer(middleware::from_fn_with_state(web, require_loopback_host))
        .layer(middleware::map_response(security_headers))
}

#[derive(Serialize)]
struct ConnectedService {
    name: String,
    origins: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    credentials: Vec<fronde_hub::services::StoredCredential>,
}

async fn list_services(State(web): State<Arc<Web>>) -> Response {
    let secrets = web.requests.secrets().map(|cards| cards.store().as_ref());
    match fronde_hub::services::list(&web.database, secrets).await {
        Ok(services) => {
            let services: Vec<_> = services
                .into_iter()
                .map(|service| ConnectedService {
                    name: service.name,
                    origins: service.origins,
                    credentials: service.credentials,
                })
                .collect();
            ([(header::CACHE_CONTROL, "no-store")], Json(services)).into_response()
        }
        Err(error) => {
            tracing::error!("cannot list services: {error:#}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn static_files(dir: &Path) -> ServeDir {
    ServeDir::new(dir).precompressed_br().precompressed_gzip()
}

/// No page may be framed by another site, sniffed into another type, or leak its address.
async fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    // A route with a stricter policy of its own keeps it.
    headers
        .entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static("frame-ancestors 'none'"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// Lets browsers keep the assets they got; a missing one is asked for again.
async fn cache_forever(mut response: Response) -> Response {
    if response.status().is_success() {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, CACHE_FOREVER);
    }
    response
}

/// A node can serve a separately deployed interface. Advertise only what that page implements.
pub(crate) async fn offers_new_conversation(site: &Path) -> bool {
    fronde_link::registry::offers_new_conversation(serve_index(site).await.headers())
}

/// Recognize the shipped opening lines only. A custom page can mention the marker in a
/// comment or elsewhere without implementing the route. An ambiguous offer is no offer.
fn index_offers_new_conversation(html: &str) -> bool {
    let mut lines = html.lines();
    lines.next() == Some("<!doctype html>")
        && lines.next() == Some(r#"<html lang="fr" data-fronde-peer-new="1">"#)
        && !lines.any(|line| line.to_ascii_lowercase().contains("data-fronde-peer-new"))
}

/// The interface's page, read at each request and checked again by browsers each time: a new
/// build names new assets.
async fn serve_index(site: &Path) -> Response {
    let index = site.join("index.html");
    match tokio::fs::read_to_string(&index).await {
        Ok(html) => {
            let mut headers = HeaderMap::new();
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            if index_offers_new_conversation(&html) {
                headers.insert(
                    fronde_link::registry::NEW_CONVERSATION_HEADER,
                    HeaderValue::from_static("1"),
                );
            }
            (headers, Html(html)).into_response()
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {
            (StatusCode::SERVICE_UNAVAILABLE, not_built(site)).into_response()
        }
        Err(error) => {
            tracing::error!("cannot read {}: {error}", index.display());
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Refuses a change that did not come from a page of Fronde's.
async fn require_same_origin(
    State(web): State<Arc<Web>>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != Method::GET && !same_origin(request.headers(), web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

/// Sends visitors who are not signed in to the sign-in page.
async fn require_sign_in(State(web): State<Arc<Web>>, request: Request, next: Next) -> Response {
    if !web.signed_in(request.headers()) {
        return Redirect::to("/sign-in").into_response();
    }
    let headers = request.headers().clone();
    let mut response = next.run(request).await;
    web.renew(&headers, &mut response);
    response
}

/// `<id>.localhost` is the origin of a paired machine: this node's own pages never answer it.
///
/// With `auth = "none"` no cookie tells the user's browser from a page of another site that
/// resolves its own name to this machine (DNS rebinding): only requests for a loopback name are
/// answered. Requests relayed by a central or a node come from it alone.
async fn require_loopback_host(
    State(web): State<Arc<Web>>,
    request: Request,
    next: Next,
) -> Response {
    let machine = crate::peers::peer_host(request.headers(), request.uri()).is_some();
    let foreign = web.sign_in.is_none() && !for_loopback_host(request.headers());
    if !web.relayed && (machine || foreign) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}

/// Whether `Host` names this machine: `localhost` or a loopback address.
pub(crate) fn for_loopback_host(headers: &HeaderMap) -> bool {
    headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
        .and_then(|host| host.parse::<Authority>().ok())
        .is_some_and(|authority| {
            let host = authority.host();
            let host = host.trim_start_matches('[').trim_end_matches(']');
            host.eq_ignore_ascii_case("localhost")
                || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
        })
}

#[derive(Deserialize)]
struct SignInForm {
    password: String,
}

async fn sign_in(
    State(web): State<Arc<Web>>,
    headers: HeaderMap,
    Form(mut form): Form<SignInForm>,
) -> Response {
    // Another site's form must not try passwords from its visitors' browsers.
    if !same_origin(&headers, web.secure_cookie) {
        form.password.zeroize();
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(sign_in) = &web.sign_in else {
        form.password.zeroize();
        return Redirect::to("/").into_response();
    };
    match sign_in
        .check(Zeroizing::new(std::mem::take(&mut form.password)))
        .await
    {
        Checked::Right => {}
        Checked::Wrong => return Redirect::to("/sign-in?error=1").into_response(),
        Checked::Busy => return Redirect::to("/sign-in?error=2").into_response(),
    }
    let mut response = Redirect::to("/").into_response();
    web.sign_cookie(&mut response);
    response
}

async fn sign_out(
    State(web): State<Arc<Web>>,
    Extension(machines): Extension<Arc<crate::peers::Machines>>,
    headers: HeaderMap,
) -> Response {
    if !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if web.sign_in.is_none() {
        return Redirect::to("/").into_response();
    }
    let signed_in = web.signed_in(&headers);
    let cookie = web.cookie("", Duration::ZERO);
    let response = ([(header::SET_COOKIE, cookie)], Redirect::to("/sign-in")).into_response();
    if signed_in {
        // The other tabs of this browser must stop. The sockets of other browsers reconnect
        // with their cookie.
        web.signed_out.send_replace(());
        // The origins of the machines have cookies of their own, which this one cannot clear.
        machines.sessions.end();
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn sign_in_with(token: &str, password: &str) -> SignIn {
        SignIn::new(&password.to_owned().into(), &token.to_owned().into())
    }

    /// The cookie holds for one password and one `server.token` only, and never holds the
    /// password.
    #[test]
    fn a_cookie_holds_for_one_password_and_token() {
        let sign_in = sign_in_with(TOKEN, "the password");
        assert!(sign_in.opens("the password"));
        assert!(!sign_in.opens("another password"));
        assert!(!sign_in.opens(""));
        let cookie = sign_in.cookie();
        assert!(sign_in.accepts(&cookie));
        assert!(!cookie.contains("password"));
        for other in [
            sign_in_with(TOKEN, "another password"),
            sign_in_with("another token, at least 32 characters", "the password"),
        ] {
            assert!(!sign_in.accepts(&other.cookie()));
        }
        assert!(!sign_in.accepts(""));
        sign_in.change("a new password");
        assert!(!sign_in.accepts(&cookie));
        assert!(sign_in.opens("a new password"));
        assert!(!sign_in.opens("the password"));
    }

    #[test]
    fn only_loopback_names_are_this_machine() {
        let for_host = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            for_loopback_host(&headers)
        };
        for host in [
            "localhost",
            "LocalHost:8484",
            "127.0.0.1:8484",
            "127.1.2.3",
            "[::1]:8484",
        ] {
            assert!(for_host(host), "{host}");
        }
        for host in [
            "evil.example:8484",
            "localhost.evil.example",
            "127.0.0.1.evil.example",
            "192.168.1.10:8484",
            "0.0.0.0:8484",
            "",
        ] {
            assert!(!for_host(host), "{host}");
        }
        assert!(!for_loopback_host(&HeaderMap::new()));
    }
}
