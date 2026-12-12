//! Optional OpenID Connect sign-in, on the central's isolated HTTPS origin only.

mod provider;
#[cfg(test)]
mod tests;

use crate::config::OidcConfig;
use crate::{Central, node_origins, people, random_text, web};
use anyhow::{Context, ensure};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;
use tokio::sync::{Mutex, OnceCell, Semaphore};
use url::Url;
use zeroize::Zeroizing;

pub(crate) const START: &str = "/central/oidc/start";
pub(crate) const CALLBACK: &str = "/central/oidc/callback";
const COOKIE: &str = "__Host-fronde_oidc";
const LIFETIME: Duration = Duration::from_secs(300);
const CAPACITY: usize = 256;
const FAILURE: &str = "/central/sign-in?error=3";

pub(crate) struct Oidc {
    config: OidcConfig,
    authority: String,
    http: reqwest::Client,
    provider: OnceCell<provider::Provider>,
    pending: Mutex<VecDeque<Attempt>>,
    // The local password form must remain usable even when the provider is slow.
    requests: Semaphore,
}

struct Attempt {
    created: Instant,
    browser: String,
    // Taking the credentials starts one exchange but leaves a revocable marker.
    login: Option<Login>,
}

struct Login {
    state: String,
    nonce: String,
    verifier: Zeroizing<String>,
}

fn position(pending: &VecDeque<Attempt>, headers: &HeaderMap) -> Option<usize> {
    let mut cookies = web::cookies(headers, COOKIE);
    let browser = cookies.next()?;
    if cookies.next().is_some() {
        return None;
    }
    pending
        .iter()
        .position(|attempt| bool::from(attempt.browser.as_bytes().ct_eq(browser.as_bytes())))
}

fn http_client() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(8))
}

impl Oidc {
    pub(crate) fn new(config: OidcConfig, domain: Option<&str>) -> anyhow::Result<Self> {
        let domain = domain
            .context("set [server] node_domain to isolate the central before enabling [oidc]")?;
        let authority = match config.public_port.map(|port| port.get()) {
            None | Some(443) => domain.to_owned(),
            Some(port) => format!("{domain}:{port}"),
        };
        let issuer = Url::parse(&config.issuer).context("invalid [oidc] issuer")?;
        ensure!(
            https_endpoint(&issuer)
                && (issuer.as_str() == config.issuer
                    || issuer.origin().ascii_serialization() == config.issuer),
            "set [oidc] issuer to an exact HTTPS issuer URL without credentials, query or fragment"
        );
        // Host cookies cross ports and paths. Keep the provider off all Fronde hosts.
        let host = issuer
            .host_str()
            .context("set a host in [oidc] issuer")?
            .trim_end_matches('.');
        ensure!(
            host != domain && node_origins::node_id(domain, host).is_none(),
            "use an [oidc] issuer host distinct from the central and its nodes"
        );
        ensure!(!config.client_id.trim().is_empty(), "set [oidc] client_id");
        ensure!(
            !config.subjects.is_empty(),
            "map a subject to a person in [oidc.subjects]"
        );
        for (subject, person) in &config.subjects {
            ensure!(
                (1..=255).contains(&subject.len())
                    && subject.is_ascii()
                    && !subject.chars().any(char::is_control),
                "use an exact, non-empty ASCII subject in [oidc.subjects]"
            );
            people::check_name(person)?;
        }
        Ok(Self {
            config,
            authority,
            http: http_client().build()?,
            provider: OnceCell::new(),
            pending: Mutex::default(),
            requests: Semaphore::new(8),
        })
    }

    fn is_own_host(&self, headers: &HeaderMap) -> bool {
        headers.get(header::HOST).is_some_and(|host| {
            host.as_bytes()
                .eq_ignore_ascii_case(self.authority.as_bytes())
        })
    }

    async fn begin(&self) -> Option<(Url, String)> {
        let _slot = self.requests.try_acquire().ok()?;
        // Never block startup or password recovery on discovery. Failed lookups are not cached.
        let provider = self
            .provider
            .get_or_try_init(|| async { provider::discover(self).await.ok_or(()) })
            .await
            .ok()?;
        let state = random_text(32).ok()?;
        let nonce = random_text(32).ok()?;
        let browser = random_text(52).ok()?;
        let (url, verifier) = provider.authorize(&state, &nonce)?;
        let mut pending = self.pending.lock().await;
        pending.retain(|attempt| attempt.created.elapsed() < LIFETIME);
        if pending.len() == CAPACITY {
            pending.pop_front();
        }
        pending.push_back(Attempt {
            created: Instant::now(),
            browser: browser.clone(),
            login: Some(Login {
                state,
                nonce,
                verifier,
            }),
        });
        Some((url, browser))
    }

    async fn claim(&self, headers: &HeaderMap, state: &str) -> Option<Login> {
        let mut pending = self.pending.lock().await;
        let index = position(&pending, headers)?;
        let attempt = &mut pending[index];
        let expected = &attempt.login.as_ref()?.state;
        // A stale tab may send the cookie of a newer attempt. Leave that one intact.
        if attempt.created.elapsed() >= LIFETIME
            || !bool::from(expected.as_bytes().ct_eq(state.as_bytes()))
        {
            return None;
        }
        attempt.login.take()
    }

    async fn take(&self, headers: &HeaderMap) -> Option<Attempt> {
        let mut pending = self.pending.lock().await;
        let index = position(&pending, headers)?;
        pending
            .remove(index)
            .filter(|attempt| attempt.created.elapsed() < LIFETIME)
    }

    async fn finish(&self, login: Login, query: Callback) -> Option<&str> {
        let provider = self.provider.get()?;
        let code = query.code?;
        if query.error.is_some()
            || query.id_token.is_some()
            || query.access_token.is_some()
            || query
                .iss
                .as_ref()
                .is_some_and(|issuer| issuer != &self.config.issuer)
            || (provider.requires_issuer && query.iss.is_none())
            || code.is_empty()
        {
            return None;
        }
        let _slot = self.requests.try_acquire().ok()?;
        let subject = provider.subject(self, &code, &login).await?;
        self.config.subjects.get(&subject).map(String::as_str)
    }
}

fn https_endpoint(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
}

/// An old tab returning from the provider must not undo a sign-out or a password sign-in.
pub(crate) async fn cancel(
    central: &Central,
    headers: &HeaderMap,
    mut response: Response,
) -> Response {
    if let Some(oidc) = &central.oidc
        && oidc.take(headers).await.is_some()
    {
        response.headers_mut().append(
            header::SET_COOKIE,
            central.cookie(COOKIE, "", Duration::ZERO),
        );
    }
    response
}

pub(crate) async fn start(State(central): State<Arc<Central>>, headers: HeaderMap) -> Response {
    let Some(oidc) = &central.oidc else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !oidc.is_own_host(&headers)
        || !web::same_origin(&headers, true)
        || headers.get_all(header::ORIGIN).iter().count() != 1
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    oidc.take(&headers).await;
    let Some((url, browser)) = oidc.begin().await else {
        return Redirect::to(FAILURE).into_response();
    };
    let mut response = Redirect::to(url.as_str()).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        central.cookie(COOKIE, &browser, LIFETIME),
    );
    response
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: Option<Zeroizing<String>>,
    iss: Option<String>,
    error: Option<serde::de::IgnoredAny>,
    id_token: Option<serde::de::IgnoredAny>,
    access_token: Option<serde::de::IgnoredAny>,
}

pub(crate) async fn callback(
    State(central): State<Arc<Central>>,
    method: Method,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let Some(oidc) = &central.oidc else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !oidc.is_own_host(&headers) || method != Method::GET {
        return StatusCode::FORBIDDEN.into_response();
    }
    // Never return or log a callback parameter, token, or provider error, even nested.
    let Ok(Query(query)) = Query::<Callback>::try_from_uri(&uri) else {
        return Redirect::to(FAILURE).into_response();
    };
    let Some(login) = oidc.claim(&headers, &query.state).await else {
        return Redirect::to(FAILURE).into_response();
    };
    let person = match oidc.finish(login, query).await {
        Some(name) => people::find(&central.db, name).await.ok().flatten(),
        None => None,
    };
    // Commit after the last await. A canceled or evicted exchange must not write either
    // cookie, even on failure: the browser may already have started a newer sign-in.
    let Some(Attempt { login: None, .. }) = oidc.take(&headers).await else {
        return Redirect::to(FAILURE).into_response();
    };
    let target = if person.is_some() {
        "/central/"
    } else {
        FAILURE
    };
    let mut response = Redirect::to(target).into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        central.cookie(COOKIE, "", Duration::ZERO),
    );
    if let Some(person) = person {
        response
            .headers_mut()
            .append(header::SET_COOKIE, central.sign_in_cookie(&person));
    }
    response
}
