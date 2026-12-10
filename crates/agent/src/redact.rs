//! What the log must not show of a turn: the tokens the agent got and the secrets that Fronde
//! holds. A value is recognised as it is, and for a service's credential also by the token or the
//! cookie values inside it. An encoded or reworded copy is not.

use fronde_db::secret_store::SecretStore;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::fmt;
use std::sync::Arc;

/// The shortest value replaced, in characters: a shorter one would wipe ordinary words.
pub const MIN_REDACTED: usize = 6;

const SECRET: &str = "<secret>";
const AGENT_ENV: &str = "<agent env>";
/// Headers of a service's credential that say where a request comes from, not who sends it.
const PUBLIC_HEADERS: [&str; 4] = ["host", "origin", "referer", "x-requested-with"];

/// What Fronde holds besides the tokens that each agent gets.
#[derive(Clone, Default)]
pub struct Held {
    /// The values the configuration names in a file or a variable.
    pub configured: Arc<[SecretString]>,
    /// The values of `[agent] env`.
    pub env: Arc<[String]>,
    /// The secrets of cards, of services and of `fronde secret`.
    pub store: Option<Arc<SecretStore>>,
}

impl fmt::Debug for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Held")
            .field("configured", &self.configured.len())
            .field("env", &self.env.len())
            .field("store", &self.store.is_some())
            .finish()
    }
}

impl Held {
    /// Reads the sealed secrets again, for those that another process stored or removed.
    pub(crate) async fn reload(&self) {
        if let Some(store) = &self.store
            && let Err(error) = store.reload_sealed().await
        {
            tracing::warn!("cannot read the stored secrets to keep them out of the log: {error:#}");
        }
    }
}

/// The values to replace, the longest first, so that none is cut by a shorter one inside it.
#[derive(Default)]
pub(crate) struct Needles(Vec<(SecretString, &'static str)>);

impl Needles {
    /// Adds what is `given` to the agent and what Fronde `held` now. What was added before stays:
    /// a single-use secret that a command consumed can still be in its output.
    pub(crate) fn collect(&mut self, given: &[(SecretString, &'static str)], held: &Held) {
        for (token, placeholder) in given {
            self.add(token.expose_secret(), placeholder);
        }
        for value in held.env.iter() {
            self.add(value, AGENT_ENV);
        }
        let stored = held.store.iter().flat_map(|store| store.values());
        for value in held.configured.iter().cloned().chain(stored) {
            self.add(value.expose_secret(), SECRET);
        }
    }

    /// A value, and what a command may show of it alone: a service's credential is JSON, its
    /// headers by name or its cookies as a list.
    fn add(&mut self, value: &str, placeholder: &'static str) {
        let value = value.trim();
        // Met before, with what is inside it.
        if !self.push(value, placeholder) {
            return;
        }
        match serde_json::from_str(value) {
            Ok(Value::Object(headers)) => {
                for (name, header) in &headers {
                    if let Some(header) = header.as_str()
                        && !PUBLIC_HEADERS.contains(&name.as_str())
                    {
                        self.add_header(name, header, placeholder);
                    }
                }
            }
            Ok(Value::Array(cookies)) => {
                for cookie in &cookies {
                    if let Some(value) = cookie.get("value").and_then(Value::as_str) {
                        self.push(value, placeholder);
                    }
                }
            }
            _ => self.add_header("", value, placeholder),
        }
    }

    fn add_header(&mut self, name: &str, value: &str, placeholder: &'static str) {
        self.push(value, placeholder);
        if let Some((scheme, token)) = value.split_once(' ')
            && ["basic", "bearer", "token"]
                .iter()
                .any(|known| scheme.eq_ignore_ascii_case(known))
        {
            self.push(token.trim(), placeholder);
        }
        if name.eq_ignore_ascii_case("cookie") {
            for (_, cookie) in value.split(';').filter_map(|pair| pair.split_once('=')) {
                self.push(cookie.trim().trim_matches('"'), placeholder);
            }
        }
    }

    /// Whether `needle` was added now.
    fn push(&mut self, needle: &str, placeholder: &'static str) -> bool {
        if needle.chars().count() < MIN_REDACTED {
            return false;
        }
        let mut at = None;
        for (index, (known, _)) in self.0.iter().enumerate() {
            let known = known.expose_secret();
            if known == needle {
                return false;
            }
            if at.is_none() && known.len() < needle.len() {
                at = Some(index);
            }
        }
        let at = at.unwrap_or(self.0.len());
        self.0.insert(at, (needle.to_owned().into(), placeholder));
        true
    }

    pub(crate) fn redact(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (needle, placeholder) in &self.0 {
            let needle = needle.expose_secret();
            if text.contains(needle) {
                text = text.replace(needle, placeholder);
            }
        }
        text
    }

    /// The bytes at the end of `text` that may be the start of a value whose end has not arrived.
    pub(crate) fn unfinished(&self, text: &str) -> usize {
        self.0
            .iter()
            .filter_map(|(needle, _)| {
                let needle = needle.expose_secret();
                let from = text.ceil_char_boundary(text.len().saturating_sub(needle.len() - 1));
                text[from..]
                    .char_indices()
                    .map(|(at, _)| &text[from + at..])
                    .find(|end| needle.starts_with(end))
                    .map(str::len)
            })
            .max()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(values: &[&str]) -> Needles {
        let mut needles = Needles::default();
        let held = Held {
            configured: values.iter().map(|value| (*value).into()).collect(),
            ..Held::default()
        };
        needles.collect(&[], &held);
        needles
    }

    #[test]
    fn a_service_credential_is_recognised_by_what_is_inside_it() {
        let needles = held(&[
            r#"{"authorization":"Bearer jeton-secret","cookie":"sid=session-secret; theme=dark","origin":"https://banque.example"}"#,
            r#"[{"name":"auth","value":"cookie-secret","domain":"banque.example"}]"#,
        ]);
        assert_eq!(
            needles.redact(
                "jeton-secret session-secret cookie-secret https://banque.example auth dark"
            ),
            "<secret> <secret> <secret> https://banque.example auth dark"
        );
        assert_eq!(
            needles.redact("authorization: Bearer jeton-secret"),
            "authorization: <secret>"
        );
    }

    #[test]
    fn a_short_value_stays() {
        let needles = held(&["12345", "123456"]);
        assert_eq!(needles.redact("12345 123456"), "12345 <secret>");
    }

    #[test]
    fn the_start_of_a_value_is_unfinished() {
        let needles = held(&["secret-é-entier"]);
        assert_eq!(needles.unfinished("le secret-é"), "secret-é".len());
        assert_eq!(needles.unfinished("secret-é-entier"), 0);
        assert_eq!(needles.unfinished("rien"), 0);
        assert_eq!(needles.unfinished("é"), 0);
        assert_eq!(needles.unfinished("les"), 1);
    }
}
