//! Bound work and the serialized result separately. A hunk or a secret is never cut in two.

use super::{ChangeKind, TurnChanges};
use crate::redact::Needles;
use fronde_protocol::changes::FileChange;
use fronde_protocol::text::first_hidden;
use regex::Regex;
use similar::TextDiff;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

pub(super) const MAX_FILE: usize = 128 * 1024;
pub(super) const MAX_BYTES: usize = 128 * 1024;
pub(super) const MAX_FILES: usize = 32;
pub(super) const MAX_LINES: usize = 1_000;

/// The checkout also holds untracked files. Only small source and documentation files belong
/// here. This is deliberately narrower than the owner's file viewer.
pub(super) fn allowed_part(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.contains(['\\', '/', ':'])
        || name.trim() != name
        || first_hidden(name, false).is_some()
        || CREDENTIAL.is_match(name)
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    let compact = lower.replace(['-', '_', ' '], "");
    let data_name = lower.rsplit_once('.').is_none_or(|(_, ext)| {
        matches!(
            ext,
            "conf" | "ini" | "json" | "toml" | "txt" | "xml" | "yaml" | "yml"
        )
    });
    !matches!(
        lower.as_str(),
        "node_modules" | "target" | "dist" | "build" | "vendor" | "__pycache__"
    ) && ![
        "secret",
        "credential",
        "password",
        "passwd",
        "passphrase",
        "privatekey",
        "idrsa",
        "ided25519",
        "apikey",
        "serviceaccount",
        "kubeconfig",
        "token",
        "auth.json",
    ]
    .iter()
    .any(|word| compact.contains(word))
        && !(data_name
            && [
                "authbackup",
                "clientkey",
                "keystore",
                "oauth",
                "sessioncookie",
                "signingkey",
                "sshkey",
                "tlskey",
            ]
            .iter()
            .any(|word| compact.contains(word)))
}

pub(super) fn source(path: &str) -> bool {
    if path.len() > 1024 || !path.split('/').all(allowed_part) {
        return false;
    }
    const EXTENSIONS: &[&str] = &[
        "rs", "c", "h", "cc", "cpp", "hpp", "cs", "go", "swift", "java", "kt", "py", "sh", "fish",
        "rb", "php", "js", "jsx", "mjs", "cjs", "ts", "tsx", "vue", "svelte", "html", "css",
        "scss", "sql", "toml", "yaml", "yml", "json", "md", "markdown", "txt", "rst", "wit", "xml",
        "proto", "lua", "zig", "ex",
    ];
    let name = path.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        name.as_str(),
        "makefile" | "dockerfile" | "readme" | "license"
    ) || name
        .rsplit_once('.')
        .is_some_and(|(_, ext)| EXTENSIONS.contains(&ext))
}

// Do not rely on file names alone. These common markers supplement, not replace, the node's
// redaction of the credentials that it holds.
static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)-----BEGIN [A-Z ]*PRIVATE KEY-----",
        r#"|(?:password|passwd|passphrase|secret|api[_-]?key|access[_-]?key(?:[_-]?id)?|(?:client|private|signing|tls)[_-]?key(?:[_-]?data)?|connection[_-]?string|token|authorization|cookie)["']?\s*[:=]\s*["']?\S+"#,
        // A password can occur in any URI scheme, even with an empty username.
        r"|://[^/\s:]*:[^/\s@]+@",
        r"|(?:gh[pousr]_|github_pat_|sk[-_]|rk_(?:live|test)_|xox[baprs]-|A(?:KIA|SIA))[A-Za-z0-9_-]{12,}",
    )).expect("credential pattern")
});

fn protected(text: &str, needles: &[&Needles]) -> bool {
    needles.iter().any(|values| values.redact(text) != text)
}

#[derive(Default)]
pub(super) struct Patch {
    pub(super) files: Vec<FileChange>,
    pub(super) partial: bool,
    bytes: usize,
    lines: usize,
    started: Option<Instant>,
}

impl Patch {
    pub(super) fn unavailable() -> Self {
        Self {
            partial: true,
            ..Self::default()
        }
    }

    pub(super) fn turn(self, seq: u64) -> TurnChanges {
        TurnChanges {
            seq,
            files: self.files,
            partial: self.partial,
        }
    }

    pub(super) fn add(
        &mut self,
        path: &str,
        old: Option<&str>,
        new: Option<&str>,
        needles: &[&Needles],
    ) {
        if old == new {
            return;
        }
        let started = self.started.get_or_insert_with(Instant::now);
        if self.files.len() >= MAX_FILES
            || started.elapsed() > Duration::from_millis(500)
            || !source(path)
            || protected(path, needles)
            || [old, new].into_iter().flatten().any(|text| {
                text.len() > MAX_FILE
                    || text.contains('\0')
                    || protected(text, needles)
                    || CREDENTIAL.is_match(text)
                    || first_hidden(&text.replace("\r\n", "\n"), true).is_some()
            })
        {
            self.partial = true;
            return;
        }
        let change = match (old, new) {
            (None, _) => ChangeKind::Added,
            (_, None) => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        };
        let diff = TextDiff::configure()
            .timeout(Duration::from_millis(25))
            .diff_lines(old.unwrap_or_default(), new.unwrap_or_default());
        let patch = diff.unified_diff().context_radius(3).to_string();
        let lines = patch.lines().count();
        if self.lines + lines > MAX_LINES || patch.len() > MAX_BYTES {
            self.partial = true;
            return;
        }
        let file = FileChange {
            path: path.to_owned(),
            change,
            additions: patch.lines().filter(|line| line.starts_with('+')).count(),
            deletions: patch.lines().filter(|line| line.starts_with('-')).count(),
            patch,
        };
        // One comma per item and room for the enclosing object, including its longest seq.
        let bytes = serde_json::to_vec(&file).expect("serializable file").len() + 1;
        if self.bytes + bytes + 128 > MAX_BYTES {
            self.partial = true;
            return;
        }
        self.lines += lines;
        self.bytes += bytes;
        self.files.push(file);
    }
}
