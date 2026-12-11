//! What the log must not show of a turn: the tokens the agent got and the secrets that Fronde
//! holds. A value is recognised as it is, in Base64 and URL-encoded, and for a service's
//! credential also by the token or the cookie values inside it. Any other encoded, cut or
//! reworded copy is not.

use agent_client_protocol::v1::schema::{
    ContentBlock, PermissionOption, PermissionOptionId, ToolCallContent, ToolCallUpdateFields,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use fronde_db::secret_store::SecretStore;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

/// The shortest value replaced, in characters: a shorter one would wipe ordinary words.
pub const MIN_REDACTED: usize = 6;

const SECRET: &str = "<secret>";
/// The shortest encoded form replaced, in characters: a shorter one would wipe parts of
/// ordinary encoded text.
const MIN_ENCODED: usize = MIN_REDACTED + 2;
/// The line length of the `base64` command without options.
const BASE64_LINE: usize = 76;
/// What URL encoding changes: all but the unreserved characters of RFC 3986.
const URL_ENCODED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');
/// Headers of a service's credential that say where a request comes from, not who sends it.
const PUBLIC_HEADERS: [&str; 4] = ["host", "origin", "referer", "x-requested-with"];

/// What Fronde holds besides the tokens that each agent gets.
#[derive(Clone, Default)]
pub struct Held {
    /// The values the configuration names in a file or a variable. Its literal values, `[agent]
    /// env` among them, are no secrets.
    pub configured: Arc<[SecretString]>,
    /// The secrets of cards, of services and of `fronde secret`.
    pub store: Option<Arc<SecretStore>>,
}

impl fmt::Debug for Held {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Held")
            .field("configured", &self.configured.len())
            .field("store", &self.store.is_some())
            .finish()
    }
}

/// The values to replace, the longest first, so that none is cut by a shorter one inside it.
#[derive(Clone, Default)]
pub(crate) struct Needles(Vec<(SecretString, &'static str)>);

impl fmt::Debug for Needles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Needles").field(&self.0.len()).finish()
    }
}

impl Needles {
    /// Adds what is `given` to the agent and what Fronde `held` now. What was added before stays:
    /// a single-use secret that a command consumed can still be in its output.
    pub(crate) fn collect(&mut self, given: &[(SecretString, &'static str)], held: &Held) {
        for (token, placeholder) in given {
            self.add(token.expose_secret(), placeholder);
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

    /// A value and its encoded copies. Whether `needle` was added now.
    fn push(&mut self, needle: &str, placeholder: &'static str) -> bool {
        if needle.chars().count() < MIN_REDACTED || !self.insert(needle, placeholder) {
            return false;
        }
        if needle.is_ascii() {
            let padded = STANDARD.encode(needle);
            // Without padding, it is also the start of what `echo` piped into `base64` prints:
            // the added line break leaves these characters as they are.
            let bare = padded.trim_end_matches('=').to_owned();
            let [first, second, third] = [0, 1, 2].map(|offset| inside_base64(needle, offset));
            // These start where the encoding starts, so their lines break where those of
            // `base64` do.
            for encoded in [&padded, &bare, &first] {
                self.insert_encoded(encoded, placeholder);
                if encoded.len() > BASE64_LINE {
                    self.insert_encoded(&wrapped(encoded), placeholder);
                }
            }
            self.insert_encoded(&second, placeholder);
            self.insert_encoded(&third, placeholder);
            let url = utf8_percent_encode(needle, URL_ENCODED).to_string();
            self.insert_encoded(&url, placeholder);
        }
        true
    }

    fn insert_encoded(&mut self, encoded: &str, placeholder: &'static str) {
        if encoded.len() >= MIN_ENCODED {
            self.insert(encoded, placeholder);
        }
    }

    /// Whether `needle` was added now.
    fn insert(&mut self, needle: &str, placeholder: &'static str) -> bool {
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

    /// Takes from `pending`, a text that is still arriving, all of it that cannot be the start
    /// of a value, without the values.
    pub(crate) fn ready(&self, pending: &mut String) -> String {
        let mut ready = self.redact(pending);
        *pending = ready.split_off(ready.len() - self.unfinished(&ready));
        ready
    }

    /// Replaces the values in each text and key of `value`.
    pub(crate) fn redact_value(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.redact(text),
            Value::Array(items) => {
                for item in items {
                    self.redact_value(item);
                }
            }
            Value::Object(entries) => {
                *entries = std::mem::take(entries)
                    .into_iter()
                    .map(|(key, mut item)| {
                        self.redact_value(&mut item);
                        (self.redact(&key), item)
                    })
                    .collect();
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    /// Gives a neutral id to each option whose id holds a value, since a card logs its ids.
    /// Returns the agent's own id for each neutral one.
    pub(crate) fn rename_options(
        &self,
        options: &mut [PermissionOption],
    ) -> HashMap<PermissionOptionId, PermissionOptionId> {
        let mut renamed = HashMap::new();
        // A neutral id never takes an id the agent gave another option: the answer would then
        // go back to the wrong option.
        let mut taken: std::collections::HashSet<String> = options
            .iter()
            .map(|option| option.option_id.0.to_string())
            .collect();
        for (index, option) in options.iter_mut().enumerate() {
            let id = &option.option_id.0;
            if self.redact(id) != **id {
                let mut neutral = format!("held-value-{index}");
                while taken.contains(&neutral) {
                    neutral.push('-');
                }
                taken.insert(neutral.clone());
                let neutral = PermissionOptionId::new(neutral);
                let own = std::mem::replace(&mut option.option_id, neutral.clone());
                renamed.insert(neutral, own);
            }
        }
        renamed
    }

    /// Replaces the values in what a permission card shows of a tool call and its options. It
    /// runs before the card is built: a cut of the card could leave a part of a value.
    pub(crate) fn redact_call(
        &self,
        tool: &mut ToolCallUpdateFields,
        options: &mut [PermissionOption],
    ) {
        let redact = |text: &mut String| *text = self.redact(text);
        let redact_path = |path: &mut PathBuf| {
            let shown = path.display().to_string();
            let redacted = self.redact(&shown);
            if redacted != shown {
                *path = redacted.into();
            }
        };
        tool.title.iter_mut().for_each(redact);
        if let Some(input) = &mut tool.raw_input {
            self.redact_value(input);
        }
        for content in tool.content.iter_mut().flatten() {
            match content {
                ToolCallContent::Content(content) => {
                    if let ContentBlock::Text(text) = &mut content.content {
                        redact(&mut text.text);
                    }
                }
                ToolCallContent::Diff(diff) => {
                    redact_path(&mut diff.path);
                    diff.old_text.iter_mut().for_each(redact);
                    redact(&mut diff.new_text);
                }
                _ => {}
            }
        }
        for location in tool.locations.iter_mut().flatten() {
            redact_path(&mut location.path);
        }
        for option in options {
            redact(&mut option.name);
        }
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

/// What Base64 shows of `value` inside a longer text, `offset` bytes after the start of a group
/// of 3 bytes: the characters that no byte before or after the value changes.
fn inside_base64(value: &str, offset: usize) -> String {
    let mut bytes = vec![0; offset];
    bytes.extend_from_slice(value.as_bytes());
    // A character holds 6 bits.
    let from = (offset * 8).div_ceil(6);
    let to = bytes.len() * 8 / 6;
    STANDARD.encode(&bytes)[from..to].to_owned()
}

/// `text`, ASCII, as the `base64` command breaks it into lines.
fn wrapped(text: &str) -> String {
    let mut wrapped = String::new();
    for (at, character) in text.chars().enumerate() {
        if at > 0 && at % BASE64_LINE == 0 {
            wrapped.push('\n');
        }
        wrapped.push(character);
    }
    wrapped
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
    fn the_base64_and_url_encoded_copies_of_a_value_are_recognised() {
        let value = "jeton:secret/+ long";
        let needles = held(&[value]);
        let padded = STANDARD.encode(value);
        assert!(padded.ends_with('='), "{padded}");
        assert_eq!(needles.redact(&padded), "<secret>");
        assert_eq!(needles.redact(padded.trim_end_matches('=')), "<secret>");
        // As `echo` piped into `base64` prints it: what stays says only that a line ended.
        let echoed = STANDARD.encode(format!("{value}\n"));
        let left = needles.redact(&echoed);
        assert!(
            left.starts_with("<secret>") && left.len() <= "<secret>".len() + 4,
            "{left}"
        );
        assert_eq!(
            needles.redact("?q=jeton%3Asecret%2F%2B%20long&p=1"),
            "?q=<secret>&p=1"
        );
    }

    #[test]
    fn a_long_value_is_recognised_in_the_lines_of_base64() {
        let value = "jeton-secret-".repeat(12);
        let needles = held(&[&value]);
        let lines = wrapped(&STANDARD.encode(format!("{value}\n")));
        assert!(lines.contains('\n'), "{lines}");
        let left = needles.redact(&lines);
        assert!(
            left.starts_with("<secret>") && left.len() <= "<secret>".len() + 4,
            "{left}"
        );
    }

    #[test]
    fn a_value_is_recognised_in_the_base64_of_a_longer_text() {
        // 14 bytes: its last group of 3 takes a byte of what follows.
        let value = "jeton-secret-1";
        let needles = held(&[value]);
        for before in ["", "u", "u:", "user:"] {
            let encoded = STANDARD.encode(format!("{before}{value} et la suite"));
            let left = needles.redact(&encoded);
            assert!(left.contains("<secret>"), "{before:?}: {left}");
            // What stays encodes what is around the value, and one character at each end.
            let around = (before.len() + " et la suite".len()) * 4 / 3 + 4;
            assert!(
                left.len() <= "<secret>".len() + around,
                "{before:?}: {left}"
            );
        }
    }

    #[test]
    fn an_encoded_form_too_short_is_not_held() {
        let needles = held(&["abcdef"]);
        // Alone, its 8 characters are enough; inside a longer text only 7 of them are sure.
        assert_eq!(needles.redact(&STANDARD.encode("abcdef")), "<secret>");
        let longer = STANDARD.encode("xabcdef!");
        assert_eq!(needles.redact(&longer), longer);
    }

    #[test]
    fn a_neutral_option_id_takes_no_id_of_another_option() {
        use agent_client_protocol::v1::schema::PermissionOptionKind;
        let needles = held(&["hidden-value"]);
        let mut options = vec![
            PermissionOption::new("hidden-value", "Allow", PermissionOptionKind::AllowOnce),
            PermissionOption::new("held-value-0", "Allow too", PermissionOptionKind::AllowOnce),
        ];
        let renamed = needles.rename_options(&mut options);
        let neutral = options[0].option_id.clone();
        assert_ne!(neutral, options[1].option_id);
        assert_eq!(renamed[&neutral].0.as_ref(), "hidden-value");
        assert_eq!(renamed.len(), 1);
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
