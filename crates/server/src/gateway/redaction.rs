use aho_corasick::{AhoCorasick, AhoCorasickBuilder, MatchKind};
use axum::http::HeaderMap;
use axum::http::header::{AUTHORIZATION, COOKIE};

const REPLACEMENT: &[u8] = b"[redacted]";

pub(super) struct Redaction {
    matcher: Option<AhoCorasick>,
    longest: usize,
}

impl Redaction {
    pub(super) fn new(headers: &HeaderMap) -> anyhow::Result<Self> {
        let mut patterns = Vec::new();
        for (name, value) in headers {
            let bytes = value.as_bytes();
            patterns.push(bytes);
            if name == AUTHORIZATION
                && let Some(space) = bytes.iter().position(|byte| *byte == b' ')
            {
                patterns.push(&bytes[space + 1..]);
            }
            if name == COOKIE {
                for cookie in bytes.split(|byte| *byte == b';') {
                    if let Some(equals) = cookie.iter().position(|byte| *byte == b'=') {
                        let value = cookie[equals + 1..].trim_ascii();
                        patterns.push(value);
                        if let Some(unquoted) = value
                            .strip_prefix(b"\"")
                            .and_then(|value| value.strip_suffix(b"\""))
                        {
                            patterns.push(unquoted);
                        }
                    }
                }
            }
        }
        patterns.retain(|pattern| !pattern.is_empty());
        let longest = patterns
            .iter()
            .map(|pattern| pattern.len())
            .max()
            .unwrap_or_default();
        let matcher = if longest == 0 {
            None
        } else {
            Some(
                AhoCorasickBuilder::new()
                    .match_kind(MatchKind::LeftmostLongest)
                    .build(patterns)?,
            )
        };
        Ok(Self { matcher, longest })
    }

    pub(super) fn is_active(&self) -> bool {
        self.matcher.is_some()
    }

    pub(super) fn lookahead(&self) -> usize {
        self.longest.saturating_sub(1)
    }

    pub(super) fn contains(&self, bytes: &[u8]) -> bool {
        self.matcher
            .as_ref()
            .is_some_and(|matcher| matcher.is_match(bytes))
    }

    /// Keep a suffix long enough to finish matching credentials that cross chunk boundaries.
    /// The caller can discard that suffix if a captured body was incomplete.
    pub(super) fn take(&self, pending: &mut Vec<u8>, complete: bool) -> Vec<u8> {
        let Some(matcher) = &self.matcher else {
            return std::mem::take(pending);
        };
        let safe = if complete {
            pending.len()
        } else {
            pending.len().saturating_sub(self.lookahead())
        };
        let mut output = Vec::new();
        let mut position = 0;
        for found in matcher
            .find_iter(&*pending)
            .take_while(|found| found.start() < safe)
        {
            output.extend_from_slice(&pending[position..found.start()]);
            output.extend_from_slice(REPLACEMENT);
            position = found.end();
        }
        let end = position.max(safe);
        output.extend_from_slice(&pending[position..end]);
        pending.drain(..end);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn response_masks_a_credential_across_frames() {
        let mut headers = HeaderMap::new();
        headers.insert(COOKIE, HeaderValue::from_static("session=sensitive"));
        let redaction = Redaction::new(&headers).unwrap();
        let mut pending = Vec::new();
        let mut output = Vec::new();
        for piece in [b"the value is sen".as_slice(), b"sitive, then the end"] {
            pending.extend_from_slice(piece);
            output.extend(redaction.take(&mut pending, false));
        }
        output.extend(redaction.take(&mut pending, true));
        assert_eq!(output, b"the value is [redacted], then the end");
    }
}
