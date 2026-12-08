use super::Browser;
use crate::web::{Web, same_origin};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use fronde_db::browser_devices;
use std::fmt::Write as _;
use std::sync::Arc;

pub(crate) fn routes(browser: Arc<Browser>) -> Router<Arc<Web>> {
    Router::new()
        .route("/auth/browser", get(list))
        .route("/auth/browser/pair", post(pair))
        .route("/auth/browser/{id}/revoke", post(revoke))
        .layer(Extension(browser))
}

const PAIR_FORM: &str =
    r#"<form method="post" action="browser/pair"><button>Créer un code</button></form>"#;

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
    body.push_str(r#"</ul><p><a href="../">Retour à Fronde</a></p>"#);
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
    match browser.pairing_code().await {
        Ok(code) => page(&format!(
            "<h1>Code d’appairage</h1><p>Saisis ce code dans l’extension Fronde dans les dix minutes.</p><p><code>{code}</code></p><p><a href=\"../browser\">Retour aux navigateurs</a></p>"
        )),
        Err(_) => database_error(),
    }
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
