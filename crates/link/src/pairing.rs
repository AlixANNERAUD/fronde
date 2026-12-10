//! The one-time codes that pair a node, and the node tokens. Only the SHA-256 digests of codes
//! and tokens are stored.

use fronde_protocol::node::PairRequest;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, OwnedMutexGuard};

/// How long a wrong pairing code waits before its answer.
const FAILURE_DELAY: Duration = Duration::from_secs(1);

/// Pairing attempts, one at a time. With the wait after a wrong code, all clients together get
/// about one guess per [`FAILURE_DELAY`].
#[derive(Default)]
pub struct Attempts(Arc<Mutex<()>>);

/// The attempt that is being checked.
pub struct Attempt {
    _guard: OwnedMutexGuard<()>,
}

impl Attempts {
    /// `None` while another attempt is checked: refused rather than queued, so that no client
    /// holds many guesses ready.
    pub fn begin(&self) -> Option<Attempt> {
        let guard = self.0.clone().try_lock_owned().ok()?;
        Some(Attempt { _guard: guard })
    }
}

impl Attempt {
    /// The code was wrong: waits before the answer, and keeps other attempts out meanwhile.
    pub async fn failed(self) {
        // In a task of its own: a client that hangs up drops its request, not the wait.
        let wait = tokio::spawn(async move {
            tokio::time::sleep(FAILURE_DELAY).await;
            drop(self);
        });
        if let Err(error) = wait.await {
            tracing::error!("the wait after a wrong pairing code failed: {error}");
        }
    }
}

/// How long a pairing code stays valid.
pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// The longest node name, in characters.
pub const MAX_NODE_NAME: usize = 64;

/// The longest platform name, in characters.
pub const MAX_PLATFORM: usize = 32;

/// The letters of the codes and passwords: Crockford's base 32, without the letters people
/// mistake for digits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// `length` random characters of [`ALPHABET`], 5 bits each.
pub fn random_text(length: usize) -> anyhow::Result<String> {
    let mut bytes = zeroize::Zeroizing::new(vec![0u8; length]);
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    // 256 is a multiple of 32: each character is uniform.
    Ok(bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
        .collect())
}

/// `length` random bytes in hexadecimal.
pub fn random_hex(length: usize) -> anyhow::Result<String> {
    let mut bytes = zeroize::Zeroizing::new(vec![0u8; length]);
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no randomness: {error}"))?;
    Ok(hex(&bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The SHA-256 digest of `text`, in hexadecimal.
pub fn digest(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

/// A new pairing code: what the owner reads, such as `K7Q2-ABCD-EF12` (60 bits), and the digest
/// to store.
pub fn new_code() -> anyhow::Result<(String, String)> {
    let text = random_text(12)?;
    let shown = format!("{}-{}-{}", &text[..4], &text[4..8], &text[8..]);
    Ok((shown, digest(&text)))
}

/// The digest of a code as an owner typed it.
pub fn code_digest(typed: &str) -> String {
    digest(&normalize_code(typed))
}

/// A new node token (256 bits) and the digest to store.
pub fn new_token() -> anyhow::Result<(String, String)> {
    let token = random_hex(32)?;
    let digest = digest(&token);
    Ok((token, digest))
}

/// The code as it was made: capitals, no dashes or spaces, and the letters that people read as
/// digits (O, I, L) as those digits.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// Refuses a request whose node identifier, name or platform is not valid. The error says what
/// is wrong.
pub fn check(request: &PairRequest) -> Result<(), String> {
    // As `Uuid` writes it: a node's identifier names its browser origin on the side that relays.
    let canonical =
        uuid::Uuid::parse_str(&request.node_id).is_ok_and(|id| id.to_string() == request.node_id);
    if !canonical {
        return Err("node_id must be a UUID; the node makes it once".into());
    }
    let name = request.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NODE_NAME || name.chars().any(char::is_control)
    {
        return Err(format!(
            "the node name must have 1 to {MAX_NODE_NAME} characters and no control character"
        ));
    }
    let platform = &request.platform;
    if platform.is_empty()
        || platform.len() > MAX_PLATFORM
        || !platform
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "the platform must have 1 to {MAX_PLATFORM} ASCII letters, digits or '_'"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_reads_as_typed() {
        assert_eq!(normalize_code("k7q2-abcd-ef12"), "K7Q2ABCDEF12");
        assert_eq!(normalize_code(" O1L I-0000 "), "01110000");
        let (shown, stored) = new_code().unwrap();
        assert_eq!(code_digest(&shown.to_lowercase()), stored);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrong_code_keeps_other_attempts_out_for_a_while() {
        let attempts = Attempts::default();
        let first = attempts.begin().unwrap();
        assert!(attempts.begin().is_none());
        let before = tokio::time::Instant::now();
        // The client gives up: the wait goes on.
        let wait = tokio::time::timeout(Duration::from_millis(10), first.failed()).await;
        assert!(wait.is_err());
        assert!(attempts.begin().is_none());
        tokio::time::sleep(FAILURE_DELAY).await;
        assert!(attempts.begin().is_some());
        assert!(before.elapsed() >= FAILURE_DELAY);
    }

    #[test]
    fn a_request_names_a_node() {
        let valid = PairRequest {
            code: "K7Q2-ABCD-EF12".into(),
            node_id: uuid::Uuid::new_v4().to_string(),
            name: "laptop".into(),
            platform: "linux".into(),
        };
        assert_eq!(check(&valid), Ok(()));
        for request in [
            PairRequest {
                node_id: "1".into(),
                ..valid.clone()
            },
            PairRequest {
                node_id: valid.node_id.to_uppercase(),
                ..valid.clone()
            },
            PairRequest {
                name: " ".into(),
                ..valid.clone()
            },
            PairRequest {
                name: "a\nb".into(),
                ..valid.clone()
            },
            PairRequest {
                platform: "linux x".into(),
                ..valid.clone()
            },
        ] {
            assert!(check(&request).is_err());
        }
    }
}
