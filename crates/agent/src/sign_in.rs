//! Run the provider's sign-in program without logging its output.

use crate::provider::Provider;
use anyhow::{Context, anyhow, ensure};
use secrecy::{ExposeSecret, SecretString};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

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
    /// Typed on its input once it starts: its answers to what it asks before the code.
    pub input: Option<&'static str>,
    /// What the login signs in to, when the provider has several: an OpenCode account's model
    /// provider. The card names it.
    pub service: Option<&'static str>,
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

/// A provider's sign-in program and the way it exchanges a code.
pub enum Login {
    Device(DeviceLogin),
    Paste(PasteLogin),
}

/// A program that reads an authorization code and saves a credential in staging.
pub struct PasteLogin {
    pub command: DeviceLogin,
    /// Move the credential from staging only after a successful exit.
    pub install: Box<dyn FnOnce() -> anyhow::Result<()> + Send + Sync>,
}

pub enum Challenge {
    Device(DeviceCode),
    Paste(String),
}

impl Login {
    pub async fn run(
        &self,
        code: oneshot::Receiver<SecretString>,
        mut show: impl FnMut(Challenge),
    ) -> anyhow::Result<()> {
        match self {
            Self::Device(login) => run(login, |code| show(Challenge::Device(code))).await,
            Self::Paste(login) => {
                run_paste(&login.command, code, |url| show(Challenge::Paste(url))).await
            }
        }
    }
}

impl PasteLogin {
    /// Let the provider prompt for the code on the owner's terminal.
    pub async fn run_in_terminal(self) -> anyhow::Result<()> {
        let mut child = self.command.command().kill_on_drop(true).spawn()?;
        let status = tokio::time::timeout(CODE_LIFETIME, child.wait())
            .await
            .context("the sign-in expired; start it again")??;
        check_status(status).context(LoginFailure::NotCompleted)?;
        (self.install)()
    }
}

impl DeviceLogin {
    /// Runs the login on the owner's terminal, which answers what it asks.
    pub async fn run_in_terminal(&self) -> anyhow::Result<()> {
        let mut child = self
            .command()
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("cannot start {}", self.program.display()))?;
        let status = tokio::time::timeout(CODE_LIFETIME, child.wait())
            .await
            .context("the sign-in expired; start it again")??;
        check_status(status).context(LoginFailure::NotCompleted)
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .env_clear()
            .envs(self.env.iter().cloned())
            .current_dir(&self.cwd);
        command
    }
}

/// Find the account's sign-in program when it needs to sign in.
pub trait SignIn: Send + Sync {
    /// Whether the account needs to sign in. With `again`, its agent said it was signed out.
    fn needs_login(
        &self,
        provider: &'static Provider,
        account: &str,
        again: bool,
    ) -> anyhow::Result<bool>;

    /// The login of `account` to run now. The caller holds the account's login lock: no other
    /// login of the account runs.
    fn login(&self, provider: &'static Provider, account: &str) -> anyhow::Result<Login>;

    /// Keeps the sign-in from a completed device login.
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
    let mut child = login
        .command()
        .stdin(if login.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", login.program.display()))
        .context(LoginFailure::NotStarted)?;
    let mut lines = output(&mut child).context(LoginFailure::NotStarted)?;
    // Held open until the program ends: some programs stop when their input closes.
    let mut typed = child.stdin.take();
    if let (Some(typed), Some(input)) = (typed.as_mut(), login.input)
        && let Err(error) = typed.write_all(input.as_bytes()).await
    {
        tracing::debug!("the login program takes no input: {error}");
    }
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
    check_status(status).context(failure)
}

async fn run_paste(
    login: &DeviceLogin,
    code: oneshot::Receiver<SecretString>,
    show: impl FnOnce(String),
) -> anyhow::Result<()> {
    let mut child = login
        .command()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {}", login.program.display()))
        .context(LoginFailure::NotStarted)?;
    let mut lines = output(&mut child).context(LoginFailure::NotStarted)?;
    let mut failure = LoginFailure::NotStarted;
    let ended = tokio::time::timeout(LOGIN_LIMIT, async {
        let url = loop {
            let line = lines
                .recv()
                .await
                .context("the login program printed no Google sign-in page")?;
            if let Some(url) = page(&strip_escapes(&line), "https://accounts.google.com/") {
                break url;
            }
        };
        failure = LoginFailure::NotCompleted;
        show(url);
        // Waiting on the child closes any input pipe the child handle still owns.
        let mut input = child
            .stdin
            .take()
            .context("the login program has no input")?;
        let code = tokio::select! {
            status = child.wait() => {
                check_status(status?)?;
                return Err(anyhow!("the login program ended before the code was sent"));
            }
            code = code => code.context("the sign-in card did not give a code")?,
        };
        let code = code.expose_secret().trim();
        ensure!(
            !code.is_empty() && !code.chars().any(char::is_control),
            "paste one authorization code or one callback address"
        );
        input.write_all(code.as_bytes()).await?;
        input.write_all(b"\n").await?;
        drop(input);
        check_status(child.wait().await?)
    })
    .await;
    ended
        .context("the sign-in expired; start it again")
        .context(failure)?
        .context(failure)
}

fn output(child: &mut tokio::process::Child) -> anyhow::Result<mpsc::UnboundedReceiver<String>> {
    let (sender, lines) = mpsc::unbounded_channel();
    let stdout = child
        .stdout
        .take()
        .context("the login program has no output")?;
    let stderr = child
        .stderr
        .take()
        .context("the login program has no error output")?;
    forward(stdout, sender.clone());
    forward(stderr, sender);
    Ok(lines)
}

fn check_status(status: std::process::ExitStatus) -> anyhow::Result<()> {
    ensure!(status.success(), "the login program ended with {status}");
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
            self.url = page(&line, "https://");
            return None;
        };
        // Alone on its line (Codex), or after "code:" (OpenCode), which draws a gutter before
        // each line, the next one of a wrapped sentence included.
        let code = match line.rsplit_once("code:") {
            Some((_, after)) => after.trim(),
            None => line.trim_start_matches(['│', '●', ' ']).trim_end(),
        };
        is_code(code).then(|| DeviceCode {
            url: url.clone(),
            code: code.to_owned(),
        })
    }
}

fn page(line: &str, prefix: &str) -> Option<String> {
    line.split_whitespace()
        .find(|word| word.starts_with(prefix))
        .map(|word| word.trim_end_matches(['.', ',', ')', '>']).to_owned())
        .filter(|url| url.len() <= MAX_URL && url.len() > "https://".len())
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

    /// What `opencode auth login` 1.19.6 prints for a device sign-in, its prompt's drawing
    /// before the page.
    #[test]
    fn reads_opencode_output() {
        let output = "\u{1b}[90m│\u{1b}[39m\n\
            \u{1b}[36m◆\u{1b}[39m  Select GitHub deployment type\n\
            \u{1b}[34m●\u{1b}[39m  Go to: https://github.com/login/device\n\
            \u{1b}[90m│\u{1b}[39m\n\
            \u{1b}[34m●\u{1b}[39m  Enter code: ABCD-1234\n";
        let code = parse(output).unwrap();
        assert_eq!(code.url, "https://github.com/login/device");
        assert_eq!(code.code, "ABCD-1234");
        let xai = "●  Go to: https://accounts.x.ai/device?user_code=WXYZ-9999\n\
            ●  Open https://accounts.x.ai/device on any device and enter code: WXYZ-9999\n";
        assert_eq!(parse(xai).unwrap().code, "WXYZ-9999");
        let wrapped = "●  Go to: https://accounts.x.ai/device\n\
            ●  Open https://accounts.x.ai/device on any device and enter code:\n\
            │  WXYZ-8888\n";
        assert_eq!(parse(wrapped).unwrap().code, "WXYZ-8888");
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
            input: None,
            service: None,
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runs_a_login_to_its_end() {
        let dir = tempfile::tempdir().unwrap();
        let login = script(
            dir.path(),
            // Both on one stream: the two streams are read apart, in no set order.
            "echo 'Open https://auth.example.com/device' >&2\necho '  WXYZ-1234' >&2\n\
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

    #[cfg(unix)]
    #[tokio::test]
    async fn types_the_answers_a_login_asks_for() {
        let dir = tempfile::tempdir().unwrap();
        let mut login = script(
            dir.path(),
            "echo 'Select a deployment'\ntest \"$(head -c1 | od -An -c | tr -d ' ')\" = '\\r' || exit 4\n\
             echo 'Go to: https://auth.example.com/device'\necho 'Enter code: WXYZ-1234'\n",
        );
        login.input = Some("\r");
        let mut codes = Vec::new();
        run(&login, |code| codes.push(code)).await.unwrap();
        assert_eq!(codes[0].code, "WXYZ-1234");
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
