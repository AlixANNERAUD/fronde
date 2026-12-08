//! Signing an account in by device code: Fronde runs the provider's own login program, which
//! prints a page and a one-time code, shows them to the person, and waits for the program to
//! end. Codex's `codex login --device-auth` is the only such program so far. Fronde never reads
//! what the program stores, and never logs its output: the code is short-lived, but it signs in
//! whoever types it first.

use crate::provider::Provider;
use anyhow::{Context, anyhow};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

/// How long a device code lives: Codex's expire after 15 minutes. The card expires with it.
pub const CODE_LIFETIME: Duration = Duration::from_secs(15 * 60);

/// The longest one-time code Fronde accepts from the login program.
const MAX_CODE: usize = 32;

/// The longest page address Fronde accepts from the login program.
const MAX_URL: usize = fronde_protocol::request::MAX_URL;

/// A login program to run, with all it gets.
#[derive(Debug)]
pub struct DeviceLogin {
    pub program: PathBuf,
    pub args: Vec<String>,
    /// Its whole environment: it inherits nothing from Fronde's.
    pub env: Vec<(String, String)>,
    pub cwd: PathBuf,
    /// A locked file that keeps every other process from signing the account in while this
    /// login runs. Dropping the login unlocks it.
    pub lock: Option<std::fs::File>,
}

/// Another login of the account runs: in this process, or in another one, such as `fronde
/// account login` in a terminal while `fronde serve` runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginBusy;

impl std::fmt::Display for LoginBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "another sign-in of this account is running, in `fronde serve` or `fronde account \
             login`: complete it or stop it, then try again",
        )
    }
}

impl std::error::Error for LoginBusy {}

/// What the person opens and types to sign the account in.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceCode {
    /// The page, over https.
    pub url: String,
    pub code: String,
}

/// Never the code.
impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCode")
            .field("url", &self.url)
            .field("code", &"[REDACTED]")
            .finish()
    }
}

/// Which accounts sign in by device code, and how: the server's, which knows where each
/// account keeps its sign-in.
pub trait SignIn: Send + Sync {
    /// Whether an agent of `provider` on `account` needs a login before it starts: false when
    /// the account is signed in, or does not sign in by device code. With `again`, the agent
    /// said it is signed out: an account that signs in by device code needs a login even if it
    /// looks signed in.
    fn needs_login(
        &self,
        provider: &'static Provider,
        account: &str,
        again: bool,
    ) -> anyhow::Result<bool>;

    /// The login of `account` to run now. The caller holds the account's login lock: no other
    /// login of the account runs.
    fn login(&self, provider: &'static Provider, account: &str) -> anyhow::Result<DeviceLogin>;

    /// Keeps the sign-in that a completed [`SignIn::login`] of `account` made.
    fn keep(&self, provider: &'static Provider, account: &str) -> anyhow::Result<()>;
}

/// Why a login did not sign the account in. It is the context of [`run`]'s error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginFailure {
    /// The login program did not start, or printed no page and code: its program is missing,
    /// or it could not reach the provider.
    NotStarted,
    /// The login program printed a code, then failed or ran out of time: the code was refused
    /// or it expired.
    NotCompleted,
}

impl std::fmt::Display for LoginFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotStarted => "the sign-in could not start",
            Self::NotCompleted => {
                "the sign-in did not complete: the code expired or was refused; start it again"
            }
        })
    }
}

/// How long a login may run: the code's lifetime and a margin for the program to end.
pub const LOGIN_LIMIT: Duration = Duration::from_secs(CODE_LIFETIME.as_secs() + 60);

/// Runs `login`, gives `on_code` the page and code it prints, once, and waits for it to end,
/// for [`LOGIN_LIMIT`] at most. Fails with a [`LoginFailure`] as context when it prints no page
/// and code, ends with a failure (the code expired, the person refused) or runs too long.
/// Dropping the future stops the program.
pub async fn run(login: &DeviceLogin, on_code: impl FnMut(DeviceCode)) -> anyhow::Result<()> {
    run_within(login, LOGIN_LIMIT, on_code).await
}

async fn run_within(
    login: &DeviceLogin,
    limit: Duration,
    mut on_code: impl FnMut(DeviceCode),
) -> anyhow::Result<()> {
    let mut child = Command::new(&login.program)
        .args(&login.args)
        .env_clear()
        .envs(login.env.iter().map(|(name, value)| (name, value)))
        .current_dir(&login.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", login.program.display()))
        .context(LoginFailure::NotStarted)?;
    let (sender, mut lines) = mpsc::unbounded_channel();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(anyhow!("the login program has no output").context(LoginFailure::NotStarted));
    };
    forward(stdout, sender.clone());
    forward(stderr, sender);
    let mut parser = Parser::default();
    let mut shown = false;
    let ended = tokio::time::timeout(limit, async {
        while let Some(line) = lines.recv().await {
            if !shown && let Some(code) = parser.line(&line) {
                on_code(code);
                shown = true;
            }
        }
        child.wait().await
    })
    .await;
    let failure = if shown {
        LoginFailure::NotCompleted
    } else {
        LoginFailure::NotStarted
    };
    let status = match ended {
        // The child is killed when it drops.
        Err(_) => {
            return Err(anyhow!(
                "{} ran longer than {} minutes",
                login.program.display(),
                limit.as_secs() / 60
            )
            .context(failure));
        }
        Ok(waited) => waited
            .context("cannot wait for the login program")
            .context(failure)?,
    };
    if !shown {
        return Err(anyhow!(
            "{} printed no sign-in page and code ({status})",
            login.program.display()
        )
        .context(failure));
    }
    if !status.success() {
        return Err(anyhow!("the login program ended with {status}").context(failure));
    }
    Ok(())
}

/// Sends each line `reader` gives until it ends.
fn forward(reader: impl AsyncRead + Unpin + Send + 'static, lines: mpsc::UnboundedSender<String>) {
    tokio::spawn(async move {
        let mut reader = BufReader::new(reader).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
}

/// Finds the page and the code in the login program's output: the first https address, then
/// the first line after it that is one code alone, such as `ABCD-EFGH`.
#[derive(Default)]
struct Parser {
    url: Option<String>,
}

impl Parser {
    fn line(&mut self, line: &str) -> Option<DeviceCode> {
        let line = strip_escapes(line);
        let Some(url) = &self.url else {
            self.url = line
                .split_whitespace()
                .find(|word| word.starts_with("https://"))
                .map(|word| word.trim_end_matches(['.', ',', ')', '>']).to_owned())
                .filter(|url| url.len() <= MAX_URL && url.len() > "https://".len());
            return None;
        };
        let code = line.trim();
        is_code(code).then(|| DeviceCode {
            url: url.clone(),
            code: code.to_owned(),
        })
    }
}

/// Groups of capital letters and digits joined by hyphens, such as `ABCD-EFGH`.
fn is_code(text: &str) -> bool {
    text.len() <= MAX_CODE
        && text.contains('-')
        && text.split('-').all(|group| {
            !group.is_empty()
                && group
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
}

/// `line` without its terminal escape sequences (colours, bold).
fn strip_escapes(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            text.push(c);
            continue;
        }
        // CSI: ESC [ parameters, then one final letter.
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() || c == '~' {
                    break;
                }
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `codex login --device-auth` 0.172 prints, colours included.
    const CODEX_OUTPUT: &str = "\u{1b}[1mWelcome to Codex\u{1b}[0m [v0.172.0]\n\
        OpenAI's command-line coding agent\n\
        \n\
        Follow these steps to sign in with ChatGPT using device code authorization:\n\
        \n\
        1. Open this link in your browser and sign in to your account\n   \
        \u{1b}[94mhttps://auth.openai.com/codex/device\u{1b}[0m\n\
        \n\
        2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \
        \u{1b}[94mABCD-EFGH2\u{1b}[0m\n\
        \n\
        Continue only if you started this login in Codex.\n";

    fn parse(output: &str) -> Option<DeviceCode> {
        let mut parser = Parser::default();
        output.lines().find_map(|line| parser.line(line))
    }

    #[test]
    fn reads_codex_output() {
        let code = parse(CODEX_OUTPUT).unwrap();
        assert_eq!(code.url, "https://auth.openai.com/codex/device");
        assert_eq!(code.code, "ABCD-EFGH2");
        assert!(!format!("{code:?}").contains("ABCD"));
    }

    #[test]
    fn needs_an_https_page_before_the_code() {
        assert_eq!(parse("ABCD-EFGH\nhttps://example.com/device\n"), None);
        assert_eq!(parse("http://example.com/device\nABCD-EFGH\n"), None);
        assert_eq!(parse("https://\nABCD-EFGH\n"), None);
    }

    #[test]
    fn a_code_is_one_word_of_capitals_digits_and_hyphens() {
        for code in ["ABCD-EFGH", "A1-B2-C3", "1234-5678"] {
            assert!(is_code(code), "{code}");
        }
        for text in [
            "ABCDEFGH",
            "abcd-efgh",
            "ABCD EFGH",
            "-ABCD",
            "ABCD--EFGH",
            "1. Open",
            "",
            "ABCDEFGHIJKLMNOP-ABCDEFGHIJKLMNOP",
        ] {
            assert!(!is_code(text), "{text}");
        }
    }

    #[cfg(unix)]
    fn script(dir: &std::path::Path, body: &str) -> DeviceLogin {
        use std::os::unix::fs::PermissionsExt as _;
        let program = dir.join("login");
        std::fs::write(&program, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        DeviceLogin {
            program,
            args: Vec::new(),
            env: vec![("PATH".into(), "/usr/bin:/bin".into())],
            cwd: dir.to_path_buf(),
            lock: None,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runs_a_login_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let login = script(
            dir.path(),
            "echo 'Open https://auth.example.com/device' >&2\necho '  WXYZ-1234'\n\
             test -z \"$HOME\" || exit 3\n",
        );
        let mut codes = Vec::new();
        run(&login, |code| codes.push(code)).await.unwrap();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].url, "https://auth.example.com/device");
        assert_eq!(codes[0].code, "WXYZ-1234");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_or_silent_login_fails() {
        let dir = tempfile::tempdir().unwrap();
        let expired = script(
            dir.path(),
            "echo https://auth.example.com/device\necho WXYZ-1234\nexit 1\n",
        );
        let error = run(&expired, |_| {}).await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<LoginFailure>(),
            Some(&LoginFailure::NotCompleted)
        );
        let text = format!("{error:#}");
        assert!(text.contains("did not complete"), "{text}");
        assert!(!text.contains("WXYZ"), "{text}");
        let silent = script(dir.path(), "exit 0\n");
        let error = run(&silent, |_| {}).await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<LoginFailure>(),
            Some(&LoginFailure::NotStarted)
        );
        assert!(
            format!("{error:#}").contains("printed no sign-in page"),
            "{error:#}"
        );
        let missing = DeviceLogin {
            program: dir.path().join("absent"),
            ..silent
        };
        let error = run(&missing, |_| {}).await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<LoginFailure>(),
            Some(&LoginFailure::NotStarted)
        );
    }

    /// A login that runs past its limit is stopped: before its code, it did not start; after,
    /// it did not complete.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_login_stops_at_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let limit = Duration::from_millis(300);
        let waits = script(
            dir.path(),
            "echo https://auth.example.com/device\necho WXYZ-1234\nexec sleep 30\n",
        );
        let error = run_within(&waits, limit, |_| {}).await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<LoginFailure>(),
            Some(&LoginFailure::NotCompleted)
        );
        assert!(format!("{error:#}").contains("ran longer"), "{error:#}");
        let silent = script(dir.path(), "exec sleep 30\n");
        let error = run_within(&silent, limit, |_| {}).await.unwrap_err();
        assert_eq!(
            error.downcast_ref::<LoginFailure>(),
            Some(&LoginFailure::NotStarted)
        );
    }
}
