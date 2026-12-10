use super::{Browser, CODE_LIFETIME};
use crate::web::{Web, same_origin};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use fronde_db::browser_devices;
use fronde_protocol::request::BROWSER_SETUP_PAGE;
use std::fmt::Write as _;
use std::sync::Arc;

pub(crate) fn routes(browser: Arc<Browser>) -> Router<Arc<Web>> {
    Router::new()
        .route("/auth/browser", get(list))
        .route(BROWSER_SETUP_PAGE, get(setup))
        .route("/auth/browser/fronde.xpi", get(firefox_package))
        .route("/auth/browser/pair", post(pair))
        .route("/auth/browser/{id}/revoke", post(revoke))
        .layer(Extension(browser))
}

// The list is at `/auth/browser` and the setup page one level below: their links differ.
const PAIR_FORM: &str =
    r#"<form method="post" action="browser/pair"><button>Créer un code</button></form>"#;
const SETUP_PAIR_FORM: &str =
    r#"<form method="post" action="pair"><button>Créer un code</button></form>"#;

const INSTALL_LINK: &str =
    r#"<p><a href="fronde.xpi">Installer l'extension dans Firefox ou Zen</a></p>"#;

const LOAD_IN_FIREFOX: &str = "<h2>Firefox et Zen</h2><p>Ce nœud n'a pas de paquet signé. Le navigateur retire une extension temporaire quand il se ferme.</p><ol><li>Dans le dépôt de Fronde, lance <code>mise run extension-build</code>.</li><li>Ouvre <code>about:debugging#/runtime/this-firefox</code>.</li><li>Choisis <strong>Charger un module complémentaire temporaire</strong>, puis <code>extension/dist/firefox/manifest.json</code>.</li></ol>";

const LOAD_IN_CHROMIUM: &str = "<h2>Chrome et Edge</h2><p>L'extension n'est pas encore publiée sur le Chrome Web Store : l'installation est manuelle.</p><ol><li>Dans le dépôt de Fronde, lance <code>mise run extension-build</code>.</li><li>Ouvre <code>chrome://extensions</code> (<code>edge://extensions</code> pour Edge) et active le mode développeur.</li><li>Choisis <strong>Charger l'extension non empaquetée</strong>, puis le dossier <code>extension/dist/chromium</code>.</li></ol>";

/// The manual steps, and the signed package when there is one.
async fn setup(
    State(web): State<Arc<Web>>,
    Extension(browser): Extension<Arc<Browser>>,
    headers: HeaderMap,
) -> Response {
    if !web.signed_in(&headers) {
        return Redirect::to("/sign-in").into_response();
    }
    let firefox = if browser.package().is_some() {
        INSTALL_LINK
    } else {
        LOAD_IN_FIREFOX
    };
    page(&format!(
        r#"<h1>Installer l'extension Fronde</h1>{firefox}{LOAD_IN_CHROMIUM}<h2>Appairer</h2><p>Après l'installation, crée un code. Clique ensuite sur l'icône Fronde dans la barre d'outils, puis sur <strong>Appairer</strong>.</p>{SETUP_PAIR_FORM}<p><a href="../../">Retour à Fronde</a></p>"#
    ))
}

async fn firefox_package(
    State(web): State<Arc<Web>>,
    Extension(browser): Extension<Arc<Browser>>,
    headers: HeaderMap,
) -> Response {
    if !web.signed_in(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let missing = || {
        (
            StatusCode::NOT_FOUND,
            "Ce nœud n'a pas de paquet signé : voir [browser] firefox_package.",
        )
            .into_response()
    };
    let Some(path) = browser.package() else {
        return missing();
    };
    match tokio::fs::read(&path).await {
        Ok(package) => (
            [
                (header::CONTENT_TYPE, "application/x-xpinstall"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            package,
        )
            .into_response(),
        Err(error) => {
            tracing::error!("cannot read {}: {error}", path.display());
            missing()
        }
    }
}

async fn list(
    State(web): State<Arc<Web>>,
    Extension(browser): Extension<Arc<Browser>>,
    headers: HeaderMap,
) -> Response {
    if !web.signed_in(&headers) {
        return Redirect::to("/sign-in").into_response();
    }
    let Ok(devices) = browser_devices::list(&browser.database).await else {
        return database_error();
    };
    let state = browser.state.lock().await;
    let mut body = format!("<h1>Navigateurs</h1>{PAIR_FORM}<ul>");
    for device in devices {
        let status = if state.connected.contains_key(&device.id) {
            "connecté"
        } else {
            "déconnecté"
        };
        let name = escape(&device.name);
        let version = escape(&device.extension_version);
        let kind = escape(&device.browser);
        let id = escape(&device.id);
        let _ = write!(
            body,
            r#"<li>{name}, {kind} {version}, {status}. Identifiant <code>{id}</code><form method="post" action="browser/{id}/revoke"><button>Révoquer</button></form></li>"#
        );
    }
    body.push_str(r#"</ul><p><a href="browser/setup">Installer l'extension</a></p><p><a href="../">Retour à Fronde</a></p>"#);
    page(&body)
}

async fn pair(
    State(web): State<Arc<Web>>,
    Extension(browser): Extension<Arc<Browser>>,
    headers: HeaderMap,
) -> Response {
    if !web.signed_in(&headers) || !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok(code) = browser.pairing_code().await else {
        return database_error();
    };
    // The extension takes the address of the page it reads the code from, and it connects to the
    // node only: a page that a central relays gives it nothing to read.
    let instructions = if web.relayed {
        format!(
            "<p>Saisis ce code dans l’extension Fronde dans les dix minutes, avec l’adresse de ton nœud (pas celle de la centrale).</p><p><code>{code}</code></p>"
        )
    } else {
        format!(
            "<p>Clique sur l’icône Fronde dans la barre d’outils, puis sur <strong>Appairer</strong>.</p><p>Sinon, saisis ce code dans l’extension Fronde dans les dix minutes.</p><p><code id=\"fronde-pairing-code\" data-seconds=\"{seconds}\">{code}</code></p>",
            seconds = CODE_LIFETIME.as_secs()
        )
    };
    page(&format!(
        "<h1>Code d’appairage</h1>{instructions}<p><a href=\"../browser\">Retour aux navigateurs</a></p>"
    ))
}

async fn revoke(
    State(web): State<Arc<Web>>,
    Extension(browser): Extension<Arc<Browser>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !web.signed_in(&headers) || !same_origin(&headers, web.secure_cookie) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match browser.revoke(&id).await {
        Ok(_) => Redirect::to("../../browser").into_response(),
        Err(_) => database_error(),
    }
}

fn database_error() -> Response {
    tracing::error!("Cannot update browser device settings. Check the node database.");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "Vérifie le journal de Fronde et réessaie.",
    )
        .into_response()
}

fn page(body: &str) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Html(format!(
            "<!doctype html><html lang=\"fr\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Navigateurs Fronde</title><body>{body}</body></html>"
        )),
    )
        .into_response()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
