//! Navigation policy for the mobile client. The node serves the chat and handles sign-in.

#[cfg(feature = "app")]
mod app;
#[cfg(feature = "app")]
pub use app::run;

use url::{Host, Origin, Url};
use uuid::Uuid;

// WebviewUrl::App with use_https_scheme(true) on Android.
#[cfg(target_os = "android")]
const LAUNCHER: &str = "https://tauri.localhost/";
#[cfg(not(target_os = "android"))]
const LAUNCHER: &str = "tauri://localhost/";

/// The launcher may choose a destination once. Never keep a handover URL or a sign-in query.
#[derive(Default)]
pub struct Navigation(Option<Destination>);

struct Destination {
    home: Url,
    machine: Option<Origin>,
}

impl Navigation {
    /// Called before a navigation. A bare address means a single node, even if it later
    /// redirects to /central/. Only choosing /central/ grants the central a handover.
    pub fn navigate(&mut self, url: &Url) -> bool {
        if self.accepts_load(url) {
            if let Some(selected) = &mut self.0
                && url == &selected.home
            {
                selected.machine = None;
            }
            return true;
        }

        if !https(url) {
            return false;
        }
        match &mut self.0 {
            None if entry(url) => {
                self.0 = Some(Destination {
                    home: url.clone(),
                    machine: None,
                });
                true
            }
            Some(selected) if selected.machine.is_none() && handover(&selected.home, url) => {
                selected.machine = Some(url.origin());
                true
            }
            _ => false,
        }
    }

    /// A reported load, including a form POST on Android, cannot expand the chosen context.
    pub fn accepts_load(&self, url: &Url) -> bool {
        if url.as_str().strip_prefix(LAUNCHER) == Some("blocked.html") {
            return true;
        }
        let Some(selected) = &self.0 else {
            return url.as_str() == LAUNCHER;
        };
        https(url)
            && (url.origin() == selected.home.origin()
                || selected.machine.as_ref() == Some(&url.origin()))
    }
}

fn https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port() != Some(0)
}

fn entry(url: &Url) -> bool {
    if url.query().is_some() || url.fragment().is_some() || !matches!(url.path(), "/" | "/central/")
    {
        return false;
    }
    match url.host() {
        Some(Host::Domain(name)) => {
            name.len() <= 253
                && name.contains('.')
                && !name.ends_with(".localhost")
                && name.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
        }
        Some(Host::Ipv4(ip)) => !matches!(ip.octets()[0], 0 | 127 | 224..=255),
        _ => false,
    }
}

/// A node with its own origin (ADR 0023). The central, not this client, validates the token.
fn handover(home: &Url, url: &Url) -> bool {
    let (Some(domain), Some((label, parent))) = (
        home.domain(),
        url.domain().and_then(|host| host.split_once('.')),
    ) else {
        return false;
    };
    home.path() == "/central/"
        && url.port() == home.port()
        && parent == domain
        && Uuid::parse_str(label).is_ok_and(|id| id.to_string() == label)
        && url.path() == "/central/enter"
        && url.fragment().is_none()
        && url
            .query()
            .and_then(|q| q.strip_prefix("token="))
            .is_some_and(|value| !value.is_empty() && !value.contains('&'))
}
