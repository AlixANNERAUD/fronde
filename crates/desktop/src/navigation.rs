//! Which addresses the window shows, and which go to the system's browser.

use url::Url;
use uuid::Uuid;

/// Where a browser pairs with the node: the form post of the install card.
const PAIR_PATH: &str = "/auth/browser/pair";
/// The page that makes a pairing code, for a browser that has to sign in first.
const BROWSERS_PATH: &str = "/auth/browser";

/// Whether the window shows `target` itself, for the node at `node`: the node's own pages, and
/// those of a paired machine, which the node serves on `<id>.localhost` (ADR 0025).
pub fn stays(node: &Url, target: &Url) -> bool {
    if target.scheme() == "about" {
        return true;
    }
    let machine = |host: &str| {
        host.strip_suffix(".localhost")
            .is_some_and(|label| Uuid::parse_str(label).is_ok_and(|id| id.to_string() == label))
    };
    target.scheme() == node.scheme()
        && target.port_or_known_default() == node.port_or_known_default()
        && target
            .host_str()
            .is_some_and(|host| Some(host) == node.host_str() || machine(host))
}

/// What the system's browser opens for `target`, which asks for a window of its own.
pub fn outside(node: &Url, target: &Url) -> Url {
    let mut opened = target.clone();
    // A browser extension cannot live in the window: the person pairs in their own browser. It
    // would open the card's form post as a plain request, which the node refuses.
    if stays(node, target) && target.path() == PAIR_PATH {
        opened.set_path(BROWSERS_PATH);
    }
    opened
}

/// Whether the window shows the node's sign-in page.
pub fn signed_out(node: &Url, shown: &Url) -> bool {
    shown.origin() == node.origin() && shown.path() == "/sign-in"
}

#[cfg(test)]
mod tests {
    use super::*;
    use fronde_protocol::request::BROWSER_SETUP_PAGE;

    const MACHINE: &str = "0b1e6a3c-9f1d-4c55-8d2a-1f2e3d4c5b6a";

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn the_window_shows_the_node_and_its_machines_only() {
        let node = url("http://127.0.0.1:4100/");
        for stays_inside in [
            "about:blank".to_owned(),
            "http://127.0.0.1:4100/settings".to_owned(),
            format!("http://{MACHINE}.localhost:4100/auth/machines/enter?token=t"),
        ] {
            assert!(stays(&node, &url(&stays_inside)), "{stays_inside}");
        }
        for leaves in [
            "https://example.org/".to_owned(),
            "mailto:a@example.org".to_owned(),
            "http://127.0.0.1:4101/".to_owned(),
            "http://localhost:4100/".to_owned(),
            "http://evil.localhost:4100/".to_owned(),
            format!("http://{MACHINE}.localhost:4101/"),
            format!("https://{MACHINE}.localhost:4100/"),
            format!("http://{MACHINE}.example.org:4100/"),
        ] {
            assert!(!stays(&node, &url(&leaves)), "{leaves}");
        }
    }

    #[test]
    fn a_browser_pairs_from_its_own_pages() {
        let node = url("http://127.0.0.1:4100/");
        let opens = |target: &str| outside(&node, &url(target)).to_string();
        assert_eq!(
            opens("http://127.0.0.1:4100/auth/browser/pair"),
            "http://127.0.0.1:4100/auth/browser"
        );
        // The page of the steps is the one the card links to.
        let setup = format!("http://127.0.0.1:4100{BROWSER_SETUP_PAGE}");
        assert_eq!(opens(&setup), setup);
        let elsewhere = "https://example.org/auth/browser/pair";
        assert_eq!(opens(elsewhere), elsewhere);
    }

    #[test]
    fn only_the_node_asks_to_sign_in() {
        let node = url("http://127.0.0.1:4100/");
        assert!(signed_out(
            &node,
            &url("http://127.0.0.1:4100/sign-in?error=1")
        ));
        assert!(!signed_out(&node, &url("http://127.0.0.1:4100/")));
        assert!(!signed_out(&node, &url("https://example.org/sign-in")));
    }
}
