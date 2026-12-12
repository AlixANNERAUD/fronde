//! Each opened machine has a browser origin of its own, `<id>.localhost`, on this node's
//! listener (ADR 0025): its pages and its service worker can reach neither the sign-in nor the
//! pages of this node. A page of this node hands the browser over with a one-time token, which
//! the origin of the machine exchanges for a cookie of its own.

use super::{Destination, Machines, failed, registered};
use crate::web::{for_loopback_host, keyed, same_origin};
use axum::extract::{Request, State};
use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use fronde_db::peers;
use fronde_hub::origin::{Locality, Origin};
use fronde_link::pairing;
use fronde_link::registry::offers_new_conversation;
use fronde_link::relay::{
    RelayError, cookies, forward, forward_websocket, is_websocket, signed_out,
};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::watch;
use tokio::time::Instant;

/// Where the origin of a machine exchanges a hand-over token.
const ENTER_PATH: &str = "/auth/machines/enter";
const NEW_CONVERSATION: &str = "/new?from=machines";
/// The cookie of the origin of a machine that opens it.
const SESSION_COOKIE: &str = "fronde_peer_session";
/// The name of the machine, which the interface reads to say where the owner is.
const NAME_COOKIE: &str = "fronde_peer_name";
/// The origin of this node that opened the machine, for the way back.
const HOME_COOKIE: &str = "fronde_peer_origin";
/// How long a browser keeps the cookies of an opened machine.
const SESSION_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a hand-over token waits for the browser to follow it.
const HANDOVER_LIFETIME: Duration = Duration::from_secs(60);
/// The cookies of this node, which another machine never needs.
const PRIVATE: [&str; 4] = [crate::web::COOKIE, SESSION_COOKIE, NAME_COOKIE, HOME_COOKIE];

/// The browsers that opened a machine. Nothing is stored: a restart or a sign-out ends them all.
pub(crate) struct Sessions {
    /// The key of the session cookies. It is not the key of this node's sign-in, so neither
    /// cookie is accepted for the other.
    key: Mutex<[u8; 32]>,
    /// The hand-over tokens not used yet, by digest.
    handovers: Mutex<HashMap<String, Handover>>,
    /// Signalled when every session ends: relayed sockets close.
    ended: watch::Sender<()>,
}

struct Handover {
    id: String,
    home: String,
    destination: Destination,
    expires: Instant,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random_key() -> anyhow::Result<[u8; 32]> {
    let mut key = [0; 32];
    getrandom::fill(&mut key).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    Ok(key)
}

impl Sessions {
    pub(crate) fn new() -> anyhow::Result<Self> {
        Ok(Self {
            key: Mutex::new(random_key()?),
            handovers: Mutex::default(),
            ended: watch::Sender::default(),
        })
    }

    /// A token that opens the machine `id` once, within [`HANDOVER_LIFETIME`].
    pub(super) fn hand_over(
        &self,
        id: &str,
        home: &str,
        destination: Destination,
    ) -> anyhow::Result<String> {
        let (token, digest) = pairing::new_token()?;
        let now = Instant::now();
        let mut handovers = lock(&self.handovers);
        handovers.retain(|_, handover| handover.expires > now);
        handovers.insert(
            digest,
            Handover {
                id: id.to_owned(),
                home: home.to_owned(),
                destination,
                expires: now + HANDOVER_LIFETIME,
            },
        );
        Ok(token)
    }

    /// Redeems `token` for the machine `id` and the page that its owner chose.
    fn take(&self, token: &str, id: &str) -> Option<Handover> {
        let handover = lock(&self.handovers).remove(&pairing::digest(token))?;
        (handover.id == id && handover.expires > Instant::now()).then_some(handover)
    }

    fn cookie(&self, id: &str) -> String {
        crate::web::hex(&keyed(lock(&self.key).as_slice(), id.as_bytes()))
    }

    fn accepts(&self, id: &str, value: &str) -> bool {
        self.cookie(id).as_bytes().ct_eq(value.as_bytes()).into()
    }

    /// Ends every session: this node's owner signed out.
    pub(crate) fn end(&self) {
        match random_key() {
            Ok(key) => *lock(&self.key) = key,
            Err(error) => tracing::error!("cannot end the sessions of the machines: {error:#}"),
        }
        lock(&self.handovers).clear();
        self.ended.send_replace(());
    }
}

/// The machine whose origin a request is for: `Host` is `<id>.localhost`, with the identifier as
/// pairing writes it.
pub(crate) fn peer_host(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    let host = match headers.get(header::HOST) {
        Some(host) => host.to_str().ok()?.parse::<Authority>().ok()?,
        // An HTTP/2 request names its host in its address.
        None => uri.authority()?.clone(),
    };
    let host = host.host().to_ascii_lowercase();
    let label = host.strip_suffix(".localhost")?;
    let id = uuid::Uuid::parse_str(label).ok()?;
    (id.to_string() == label).then(|| label.to_owned())
}

/// The address that opens the machine `id`: its origin, on the port that the browser uses for
/// this node. `None` unless the page of this node is on loopback, where `<id>.localhost` names
/// this same node.
pub(super) fn entry_address(headers: &HeaderMap, id: &str, token: &str) -> Option<String> {
    // The identifier becomes a host name: only the canonical form, whatever the database holds.
    if !for_loopback_host(headers)
        || !uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
    {
        return None;
    }
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let (scheme, _) = header(header::ORIGIN)?.split_once("://")?;
    let port = header(header::HOST)?.parse::<Authority>().ok()?.port_u16();
    let port = port.map(|port| format!(":{port}")).unwrap_or_default();
    Some(format!(
        "{scheme}://{id}.localhost{port}{ENTER_PATH}?token={token}"
    ))
}

/// Serves the origin of a machine: every request for `<id>.localhost` goes to that machine or is
/// refused. None reaches this node's own pages or endpoints.
pub(crate) async fn relay(
    State(machines): State<Arc<Machines>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(id) = peer_host(request.headers(), request.uri()) else {
        return next.run(request).await;
    };
    if request.uri().path() == ENTER_PATH {
        return enter(&machines, &id, request).await;
    }
    let websocket = is_websocket(request.headers());
    // Subscribed before the checks, so that no end and no removal is missed.
    let signals = websocket.then(|| {
        (
            machines.sessions.ended.subscribe(),
            machines.registry.revocations(),
        )
    });
    if !cookies(request.headers(), SESSION_COOKIE)
        .any(|value| machines.sessions.accepts(&id, value))
    {
        if websocket {
            return signed_out(request).await;
        }
        return closed_page(request.headers());
    }
    // The page of another origin, another machine's included, gets nothing with this cookie.
    if (websocket || request.headers().contains_key(header::ORIGIN))
        && !same_origin(request.headers(), false)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let peer = match peers::find(&machines.database, &id).await {
        Ok(Some(peer)) => peer,
        Ok(None) => return closed_page(request.headers()),
        Err(error) => return failed(error),
    };
    let node = registered(&peer);
    let Some(connection) = machines.registry.connection(&node).await else {
        return offline_page(&peer.name, request.headers());
    };
    if let Some((mut ended, revoked)) = signals {
        let closed = {
            let machines = machines.clone();
            async move {
                tokio::select! {
                    _ = ended.changed() => {}
                    () = machines.registry.removal(revoked, &node) => {}
                }
            }
        };
        return forward_websocket(connection.sender, request, &PRIVATE, closed)
            .await
            .unwrap_or_else(unreachable_machine);
    }
    // Both the link and the served UI can change between the choice and the page load.
    // A previous UI would redirect the owner to the existing thread in simple mode.
    let new_chat = request
        .uri()
        .path_and_query()
        .is_some_and(|path| path.as_str() == NEW_CONVERSATION);
    let home = if new_chat {
        return_origin(request.headers())
    } else {
        None
    };
    if new_chat && !connection.can_start {
        return unavailable_page(home);
    }
    let mut response = forward(connection.sender, request, &PRIVATE)
        .await
        .unwrap_or_else(unreachable_machine);
    if new_chat
        && (response.status() != StatusCode::OK || !offers_new_conversation(response.headers()))
    {
        return unavailable_page(home);
    }
    response
        .headers_mut()
        .append(header::CACHE_CONTROL, HeaderValue::from_static("private"));
    response
}

/// `GET /auth/machines/enter?token=…` on the origin of a machine: the hand-over token becomes
/// the cookie of that origin.
async fn enter(machines: &Machines, id: &str, request: Request) -> Response {
    let (request, _) = request.into_parts();
    let token = url::form_urlencoded::parse(request.uri.query().unwrap_or_default().as_bytes())
        .find(|(name, _)| name == "token");
    let handover = match token {
        Some((_, token)) if request.method == Method::GET => machines.sessions.take(&token, id),
        _ => None,
    };
    let Some(Handover {
        home, destination, ..
    }) = handover
    else {
        return closed_page(&request.headers);
    };
    let peer = match peers::find(&machines.database, id).await {
        Ok(Some(peer)) => peer,
        Ok(None) => return closed_page(&request.headers),
        Err(error) => return failed(error),
    };
    if matches!(destination, Destination::NewConversation)
        && !machines
            .registry
            .connection(&registered(&peer))
            .await
            .is_some_and(|link| link.can_start)
    {
        return unavailable_page(Origin::parse(&home).ok());
    }
    let secure = if home
        .get(..6)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https:"))
    {
        "; Secure"
    } else {
        ""
    };
    let page = match destination {
        Destination::Home => "/",
        Destination::NewConversation => NEW_CONVERSATION,
    };
    let mut response = Redirect::to(page).into_response();
    for (name, value, hidden) in [
        (SESSION_COOKIE, machines.sessions.cookie(id), "; HttpOnly"),
        (NAME_COOKIE, encoded(&peer.name), ""),
        (HOME_COOKIE, encoded(&home), ""),
    ] {
        // No `Domain`: the browser sends the cookie to this origin's host only.
        let cookie = format!(
            "{name}={value}{hidden}; SameSite=Lax; Path=/; Max-Age={}{secure}",
            SESSION_LIFETIME.as_secs()
        );
        let cookie = HeaderValue::from_str(&cookie).expect("encoded values and ASCII attributes");
        response.headers_mut().append(header::SET_COOKIE, cookie);
    }
    response
}

/// `value` as `decodeURIComponent` reads it back, which keeps `+` as it is.
fn encoded(value: &str) -> String {
    let value: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
    value.replace('+', "%20")
}

fn unreachable_machine(error: RelayError) -> Response {
    tracing::debug!("a request to a paired machine failed: {error}");
    StatusCode::BAD_GATEWAY.into_response()
}

fn return_origin(headers: &HeaderMap) -> Option<Origin> {
    cookies(headers, HOME_COOKIE)
        .next()
        .and_then(|home| Origin::parse(&percent_decode_str(home).decode_utf8_lossy()).ok())
}

/// A page of this node on the origin of a machine, with the way back when the browser knows it.
fn page(status: StatusCode, title: &str, text: &str, home: Option<Origin>) -> Response {
    // The machine can write its cookie, so only an address of this machine becomes a link.
    let back = home
        .filter(|home| home.locality() == Locality::Loopback)
        .map(|home| format!("<p><a href=\"{home}/connections\">Revenir à ce nœud</a></p>"))
        .unwrap_or_default();
    let title = title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let page = format!(
        "<!doctype html><html lang=\"fr\"><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width\"><title>{title}</title><body><h1>{title}</h1>\
         <p>{text}</p>{back}</body></html>"
    );
    (status, [(header::CACHE_CONTROL, "no-store")], Html(page)).into_response()
}

fn closed_page(headers: &HeaderMap) -> Response {
    page(
        StatusCode::FORBIDDEN,
        "Machine fermée",
        "Ouvre cette machine depuis « Mes connexions » de ton nœud.",
        return_origin(headers),
    )
}

fn offline_page(name: &str, headers: &HeaderMap) -> Response {
    page(
        StatusCode::SERVICE_UNAVAILABLE,
        &format!("{name} est hors ligne"),
        "Vérifie que Fronde tourne sur cette machine.",
        return_origin(headers),
    )
}

fn unavailable_page(home: Option<Origin>) -> Response {
    page(
        StatusCode::CONFLICT,
        "Nouvelle conversation indisponible",
        "Vérifie la connexion et la version de Fronde sur cette machine, puis réessaie depuis « Mes connexions ».",
        home,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "7f6c3b1a-52a4-4d0e-9a51-0c2b8f3d6e11";

    #[test]
    fn only_a_known_unambiguous_offer_enables_new_conversations() {
        use fronde_link::registry::NEW_CONVERSATION_HEADER;

        let mut headers = HeaderMap::new();
        assert!(!offers_new_conversation(&headers));
        headers.insert(NEW_CONVERSATION_HEADER, HeaderValue::from_static("2"));
        assert!(!offers_new_conversation(&headers));
        headers.insert(NEW_CONVERSATION_HEADER, HeaderValue::from_static("1"));
        assert!(offers_new_conversation(&headers));
        headers.append(NEW_CONVERSATION_HEADER, HeaderValue::from_static("2"));
        assert!(!offers_new_conversation(&headers));
    }

    #[test]
    fn only_a_pairing_identifier_names_the_origin_of_a_machine() {
        let host = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            peer_host(&headers, &Uri::from_static("/"))
        };
        assert_eq!(host(&format!("{ID}.localhost:8484")), Some(ID.to_owned()));
        assert_eq!(
            host(&format!("{}.LOCALHOST", ID.to_uppercase())),
            Some(ID.to_owned())
        );
        for other in [
            "localhost:8484".to_owned(),
            "fronde.localhost".to_owned(),
            format!("{ID}.localhost."),
            format!("{ID}.example.org"),
            format!("x.{ID}.localhost"),
            format!("{}.localhost", ID.replace('-', "")),
        ] {
            assert_eq!(host(&other), None, "{other}");
        }
    }

    #[test]
    fn the_origin_of_a_page_includes_its_subdomain() {
        let allowed = |origin: &str, host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::ORIGIN, HeaderValue::from_str(origin).unwrap());
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            same_origin(&headers, false)
        };
        assert!(allowed("http://a.localhost:8484", "a.localhost:8484"));
        for (origin, host) in [
            ("http://a.localhost:8484", "localhost:8484"),
            ("http://localhost:8484", "a.localhost:8484"),
            ("http://a.localhost:8484", "b.localhost:8484"),
            ("http://a.localhost:8485", "a.localhost:8484"),
            ("null", "a.localhost:8484"),
        ] {
            assert!(!allowed(origin, host), "{origin} for {host}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_hand_over_token_works_once_and_expires() {
        let sessions = Sessions::new().unwrap();
        let home = "http://localhost:8484";
        let token = sessions
            .hand_over(ID, home, Destination::NewConversation)
            .unwrap();
        let opened = sessions.take(&token, ID).unwrap();
        assert_eq!(opened.home, home);
        assert!(matches!(opened.destination, Destination::NewConversation));
        assert!(sessions.take(&token, ID).is_none());

        // A token of one machine does not open another, and is used up.
        let token = sessions.hand_over(ID, home, Destination::Home).unwrap();
        assert!(sessions.take(&token, "another").is_none());
        assert!(sessions.take(&token, ID).is_none());

        let token = sessions.hand_over(ID, home, Destination::Home).unwrap();
        tokio::time::advance(HANDOVER_LIFETIME + Duration::from_secs(1)).await;
        assert!(sessions.take(&token, ID).is_none());
    }

    #[test]
    fn a_session_cookie_holds_for_one_machine_until_the_sessions_end() {
        let sessions = Sessions::new().unwrap();
        let cookie = sessions.cookie(ID);
        assert!(sessions.accepts(ID, &cookie));
        assert!(!sessions.accepts("another", &cookie));
        sessions.end();
        assert!(!sessions.accepts(ID, &cookie));
    }
}
