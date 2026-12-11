//! `exec_in_folder`: a thread's agent asks the node to run a program in a folder outside its
//! own folders, confined to that folder.
//!
//! The node runs it only in a folder the owner approved, on a card: once, for the thread (kept
//! in memory), or for good (`exec_approvals` in the database). Only a turn the owner's message
//! started may ask, and never a sub-agent. The server runs the command ([`Runner`]), so that the
//! hub does not depend on the agent.

use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool_with_context};
use crate::user::{Asking, NotShown};
use async_trait::async_trait;
use fronde_db::{DatabaseConnection, exec_approvals};
use fronde_protocol::request::{MAX_PERMISSION_BODY, MAX_PERMISSION_LINE};
use fronde_protocol::text::{Notes, hidden, line};
use fronde_protocol::{Card, PermissionChoice, PermissionKind, Response, ThreadId, ToolKind};
use fronde_requests::{Ask, Caller, Resolution};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The tool's name.
pub const TOOL: &str = "exec_in_folder";

/// How long a command runs at most when the call does not say: 10 minutes.
pub const DEFAULT_TIMEOUT_MS: u64 = 600_000;
const MIN_TIMEOUT_MS: u64 = 1_000;
/// The longest a command may run: one hour.
pub const MAX_TIMEOUT_MS: u64 = 3_600_000;
/// How long the card waits for the owner.
const CARD_TIMEOUT: Duration = Duration::from_secs(600);

const DESCRIPTION: &str = "Run a program in a folder outside your own folders, confined to that folder, once the owner approves it on a card. Use it when a command fails with \"Permission denied\" on a path outside your folders. folder is an absolute path; write: true only when the program must change files there. The program also reads and writes your working folder. Only in a turn the owner's message started. Never retry a refused folder. From a shell: `fronde exec --in <folder> [--write] -- <program> [args]`, with a shell timeout of 10 minutes or more.";

const ONCE: &str = "once";
const CONVERSATION: &str = "conversation";
const ALWAYS: &str = "always";
const REFUSE: &str = "refuse";

/// A program to run in an approved folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    /// Canonical, as [`Runner::folder`] gave it.
    pub folder: PathBuf,
    pub write: bool,
    pub timeout: Duration,
}

/// How a command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Exit(i32),
    Signal(i32),
    TimedOut,
    /// Its turn ended or was stopped.
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub end: End,
}

/// A folder a command may run in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Canonical.
    pub path: PathBuf,
    /// When it holds the thread's working folder, whether the command writes that one: it keeps
    /// the thread's access, whatever the command asks of `path`.
    pub thread_folder: Option<bool>,
}

/// What the server does for `exec_in_folder`.
#[async_trait]
pub trait Runner: Send + Sync {
    /// `folder`, when a command of `thread` may run in it, with write access when `write`; else
    /// why not and what to do.
    async fn folder(&self, thread: ThreadId, folder: &Path, write: bool) -> Result<Folder, String>;

    /// The title of `thread`, for its card.
    async fn thread_title(&self, thread: ThreadId) -> Option<String>;

    /// While `turn` is the running turn of `thread` and the owner's message started it: a token
    /// cancelled when it is stopped or ends.
    async fn owner_turn(&self, thread: ThreadId, turn: Option<u64>) -> Option<CancellationToken>;

    /// Runs `command` for `thread`, confined to its folder, until it ends, its time is up or
    /// `stop` is cancelled. Dropping the future kills it.
    async fn run(
        &self,
        thread: ThreadId,
        command: &Command,
        stop: CancellationToken,
    ) -> anyhow::Result<Output>;
}

#[derive(Deserialize, JsonSchema)]
struct ExecArgs {
    /// The folder to run in: an absolute path to an existing folder.
    folder: String,
    /// The program: a name found on PATH, or a path, relative to the folder.
    program: String,
    /// Its arguments, one string each: no shell reads them.
    #[serde(default)]
    args: Vec<String>,
    /// Lets the program create, change and delete files in the folder.
    #[serde(default)]
    write: bool,
    /// How long it may run, in milliseconds: 1000 to 3600000 (default 600000).
    timeout_ms: Option<u64>,
}

struct Exec {
    db: DatabaseConnection,
    asking: Asking,
    runner: Arc<dyn Runner>,
    /// The folders approved for a thread, with whether it may write there; gone at a restart.
    conversation: Mutex<HashMap<(ThreadId, PathBuf), bool>>,
}

pub(crate) fn tool(db: DatabaseConnection, asking: Asking, runner: Arc<dyn Runner>) -> Tool {
    let exec = Arc::new(Exec {
        db,
        asking,
        runner,
        conversation: Mutex::default(),
    });
    typed_tool_with_context(
        TOOL,
        DESCRIPTION,
        false,
        move |context: CallContext, args: ExecArgs| {
            let exec = exec.clone();
            async move {
                match exec.call(&context, args).await {
                    Ok(output) | Err(output) => output,
                }
            }
        },
    )
}

impl Exec {
    async fn call(&self, context: &CallContext, args: ExecArgs) -> Result<ToolOutput, ToolOutput> {
        let Caller::Thread(thread) = context.caller else {
            return Err(ToolOutput::error(
                "exec_in_folder is for Fronde's own agents: run the command yourself",
            ));
        };
        let command = check(&args)?;
        let sub_agent = match &self.asking.threads {
            Some(threads) => threads.is_sub_agent(thread).await,
            None => true,
        };
        if sub_agent {
            return Err(ToolOutput::error(
                "a sub-agent runs no command outside its folders; say in your answer what you need and why",
            ));
        }
        let ended = self.owner_turn(thread, context).await?;
        let folder = self
            .runner
            .folder(thread, &command.folder, command.write)
            .await
            .map_err(ToolOutput::error)?;
        let command = Command {
            folder: folder.path.clone(),
            ..command
        };
        // The card cannot hide a part of what runs, and it cuts a long argument into lines,
        // where a secret would not be recognised. The same applies without a card.
        let texts: Vec<&str> = [args.folder.as_str(), utf8(&command.folder)?]
            .into_iter()
            .chain([command.program.as_str()])
            .chain(command.args.iter().map(String::as_str))
            .collect();
        if self
            .asking
            .requests
            .holds_secret(&context.caller, &texts)
            .await
        {
            return Err(ToolOutput::error(
                "the folder, the program or an argument holds a secret that the user keeps, so the command did not run. Never put it on a command line: have the program read it from a file, and ask the user to put it there if no file holds it",
            ));
        }
        if !self.approved(thread, &command).await? {
            self.ask(thread, context, &command, folder.thread_folder)
                .await?;
            // The owner may have answered long after: the folder is judged again.
            let again = self
                .runner
                .folder(thread, &command.folder, command.write)
                .await;
            if again != Ok(folder) {
                return Err(ToolOutput::error(
                    "the folder changed while the owner decided, so the command did not run; ask again",
                ));
            }
        }
        let output = tokio::select! {
            output = self.runner.run(thread, &command, ended) => output,
            // Dropping the run kills the command.
            () = context.cancelled.cancelled() => {
                return Err(ToolOutput::error("the call was cancelled and the command stopped"));
            }
        };
        match output {
            Ok(output) => Ok(result(&command, output)),
            Err(error) => {
                tracing::error!("exec_in_folder cannot run a command: {error:#}");
                Err(ToolOutput::error(format!(
                    "the command did not run: {error:#}"
                )))
            }
        }
    }

    async fn owner_turn(
        &self,
        thread: ThreadId,
        context: &CallContext,
    ) -> Result<CancellationToken, ToolOutput> {
        self.runner
            .owner_turn(thread, context.turn)
            .await
            .ok_or_else(|| {
                ToolOutput::error(
                    "exec_in_folder works only during a turn the owner's message started: this call came out of such a turn. Do not retry now; say what you need and wait for the owner's next message",
                )
            })
    }

    /// Whether an earlier answer of the owner's covers this command.
    async fn approved(&self, thread: ThreadId, command: &Command) -> Result<bool, ToolOutput> {
        let covers = |write: bool| write || !command.write;
        let in_conversation = self
            .conversation()
            .get(&(thread, command.folder.clone()))
            .is_some_and(|write| covers(*write));
        if in_conversation {
            return Ok(true);
        }
        let stored = exec_approvals::find(&self.db, utf8(&command.folder)?)
            .await
            .map_err(database)?;
        Ok(stored.is_some_and(|approval| covers(approval.write)))
    }

    /// Asks the owner on a card and keeps the approval for as long as they say.
    async fn ask(
        &self,
        thread: ThreadId,
        context: &CallContext,
        command: &Command,
        thread_folder: Option<bool>,
    ) -> Result<(), ToolOutput> {
        let title = self.runner.thread_title(thread).await.unwrap_or_default();
        // Before the card cuts it: a cut secret would not be recognised.
        let title = self.asking.requests.redactor(&context.caller).await(&title);
        let card = card(thread, &title, command, thread_folder)?;
        let ask = Ask {
            topic: context.topic.clone(),
            turn: context.turn,
            caller: context.caller.clone(),
            client_request_id: None,
            card,
            // "Toujours" lasts: no sub-agent and no turn of wake origin may ask it.
            admin_only: true,
            timeout: CARD_TIMEOUT,
            tied: true,
            secret_fields: false,
            proposal: None,
        };
        let waiter = self
            .asking
            .open(TOOL, context, ask)
            .await
            .map_err(|reason| {
                ToolOutput::error(match reason {
                    NotShown::Refused(message) => message,
                    NotShown::TurnOver => {
                        "your turn ended before the card was shown; the command did not run".into()
                    }
                    NotShown::Reused(_) | NotShown::Failed => {
                        "the card could not be shown, so the command did not run; say in your reply what you need".into()
                    }
                })
            })?;
        let request = waiter.id();
        let resolution = tokio::select! {
            biased;
            resolution = waiter.wait() => resolution,
            () = context.cancelled.cancelled() => {
                if let Err(error) = self.asking.requests.cancel(request).await {
                    tracing::error!("cannot cancel request {request}: {error:#}");
                }
                Resolution::Cancelled
            }
        };
        let choice = match &resolution {
            Resolution::Answered(Response::Permission { choice }) => choice.as_str(),
            Resolution::Declined => REFUSE,
            Resolution::Expired => {
                return Err(ToolOutput::error(
                    "the owner did not answer, so the command did not run; continue without it and say what you need",
                ));
            }
            _ => {
                return Err(ToolOutput::error(
                    "the card closed with the turn, so the command did not run",
                ));
            }
        };
        match choice {
            ONCE => {}
            CONVERSATION => {
                *self
                    .conversation()
                    .entry((thread, command.folder.clone()))
                    .or_default() |= command.write;
            }
            ALWAYS => exec_approvals::add(&self.db, utf8(&command.folder)?, command.write)
                .await
                .map_err(database)?,
            _ => {
                return Err(ToolOutput::error(
                    "the owner refused this command. Do not run it again and do not ask for this folder again; continue without it, or say what you need",
                ));
            }
        }
        Ok(())
    }

    fn conversation(&self) -> std::sync::MutexGuard<'_, HashMap<(ThreadId, PathBuf), bool>> {
        self.conversation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// The command the arguments describe, its folder as given, or what to fix in them.
fn check(args: &ExecArgs) -> Result<Command, ToolOutput> {
    if args.program.trim().is_empty() {
        return Err(ToolOutput::error(
            "program is empty; name the program to run",
        ));
    }
    let strings = [&args.folder, &args.program].into_iter().chain(&args.args);
    if strings.into_iter().any(|text| text.contains('\0')) {
        return Err(ToolOutput::error(
            "folder, program and args cannot hold a NUL character; remove it",
        ));
    }
    let timeout = args.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout) {
        return Err(ToolOutput::error(format!(
            "timeout_ms {timeout} is out of range; give {MIN_TIMEOUT_MS} to {MAX_TIMEOUT_MS}, or leave it out for {DEFAULT_TIMEOUT_MS}"
        )));
    }
    Ok(Command {
        program: args.program.clone(),
        args: args.args.clone(),
        folder: PathBuf::from(&args.folder),
        write: args.write,
        timeout: Duration::from_millis(timeout),
    })
}

/// The permission card of `command`: the thread, the access, the folder and the whole command,
/// never cut. `thread_folder` is [`Folder::thread_folder`].
fn card(
    thread: ThreadId,
    title: &str,
    command: &Command,
    thread_folder: Option<bool>,
) -> Result<Card, ToolOutput> {
    let title = line(title, 80, &mut Notes::default());
    let access = |write| {
        if write {
            "lecture et écriture"
        } else {
            "lecture seule"
        }
    };
    // The access comes before the folder: a long path must not push it out of the lines that a
    // folded card shows.
    let mut body = vec![
        format!("Conversation : {title} (n° {thread})"),
        format!("Accès : {}", access(command.write)),
    ];
    if let Some(write) = thread_folder {
        body.push(format!(
            "Le dossier de la conversation garde son accès : {}",
            access(write)
        ));
    }
    let folder = utf8(&command.folder)?;
    let readable = shown(folder);
    body.extend(wrapped(&format!("Dossier : {readable}")));
    // Letters of other scripts can look like these: the escaped form tells them apart. It is
    // made from the readable one, so that the two lines differ only by these letters.
    if !folder.is_ascii() {
        body.extend(wrapped(&format!(
            "Le même, caractères non ASCII échappés : {}",
            ascii(&readable)
        )));
    }
    body.push("Commande :".into());
    let arguments: Vec<String> = std::iter::once(&command.program)
        .chain(&command.args)
        .map(|argument| shown(argument))
        .collect();
    // `$ `, so that a program's name and its arguments cannot pass for a line of the card.
    let together = format!("{PROMPT}{}", arguments.join(" "));
    if together.chars().count() <= MAX_PERMISSION_LINE {
        body.push(together);
    } else {
        // One argument per line, each marked, so that an argument cannot pass for a line of
        // the card.
        body.extend(
            arguments
                .iter()
                .flat_map(|argument| wrapped(&format!("{ARGUMENT}{argument}"))),
        );
    }
    body.push(String::new());
    body.push(
        "« Pour cette conversation » et « Toujours pour ce dossier » valent pour toute commande lancée dans ce dossier avec cet accès."
            .into(),
    );
    let option = |id: &str, kind, label: &str| PermissionChoice {
        id: id.into(),
        kind,
        label: Some(label.into()),
        detail: None,
    };
    let card = Card::Permission {
        title: "Lancer une commande dans un dossier".into(),
        tool: Some(ToolKind::Execute),
        body: Some(body.join("\n")),
        options: vec![
            option(ONCE, PermissionKind::AllowOnce, "Cette fois"),
            option(
                CONVERSATION,
                PermissionKind::AllowAlways,
                "Pour cette conversation",
            ),
            option(
                ALWAYS,
                PermissionKind::AllowAlways,
                "Toujours pour ce dossier",
            ),
            option(REFUSE, PermissionKind::RejectOnce, "Refuser"),
        ],
        truncated: false,
        replaced: false,
    };
    card.check().map_err(|_| {
        ToolOutput::error(format!(
            "the command is too long to show whole on the card (at most {MAX_PERMISSION_BODY} characters); put it in a script file and run the script"
        ))
    })?;
    Ok(card)
}

/// `argument` as the card shows it: quoted as a shell would take it, with every character a card
/// cannot show escaped.
fn shown(argument: &str) -> String {
    if !argument.chars().any(hidden)
        && let Ok(quoted) = shlex::try_quote(argument)
    {
        return quoted.into_owned();
    }
    let escaped: String = argument
        .chars()
        .map(|c| match c {
            '\n' => "\\n".into(),
            '\r' => "\\r".into(),
            '\t' => "\\t".into(),
            '\\' => "\\\\".into(),
            '"' => "\\\"".into(),
            c if hidden(c) => format!("\\u{{{:x}}}", u32::from(c)),
            c => c.to_string(),
        })
        .collect();
    format!("\"{escaped}\"")
}

/// `text` with each character that is not printable ASCII as its code point: a control character
/// would add a line to the card, or hide one.
fn ascii(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            ' '..='~' => c.to_string(),
            c => format!("\\u{{{:x}}}", u32::from(c)),
        })
        .collect()
}

/// `text` cut into lines that a card accepts. Each line after the first starts with
/// [`CONTINUED`], so that a long path or argument cannot start a line that looks like one of the
/// card's own, such as `Accès : …`.
fn wrapped(text: &str) -> Vec<String> {
    let characters: Vec<char> = text.chars().collect();
    let first = characters.len().min(MAX_PERMISSION_LINE);
    let (head, rest) = characters.split_at(first);
    let width = MAX_PERMISSION_LINE - CONTINUED.chars().count();
    std::iter::once(head.iter().collect())
        .chain(
            rest.chunks(width)
                .map(|chunk| format!("{CONTINUED}{}", chunk.iter().collect::<String>())),
        )
        .collect()
}

/// The start of a line that continues the line above it.
const CONTINUED: &str = "↳ ";

/// The start of the line of a command that fits on one.
const PROMPT: &str = "$ ";

/// The start of each argument's line when the command does not fit on one line.
const ARGUMENT: &str = "• ";

fn utf8(folder: &Path) -> Result<&str, ToolOutput> {
    folder
        .to_str()
        .ok_or_else(|| ToolOutput::error("the folder's path is not valid UTF-8; rename it"))
}

fn database(error: impl std::fmt::Display) -> ToolOutput {
    tracing::error!("exec_in_folder cannot use its approvals: {error}");
    ToolOutput::error("the approvals cannot be read or written, so the command did not run")
}

fn result(command: &Command, output: Output) -> ToolOutput {
    let mut value = json!({
        "folder": command.folder,
        "stdout": output.stdout,
        "stderr": output.stderr,
    });
    let (field, end): (&str, Value) = match output.end {
        End::Exit(code) => ("exit_code", code.into()),
        End::Signal(signal) => ("signal", signal.into()),
        End::TimedOut => ("timed_out", true.into()),
        End::Stopped => ("stopped", true.into()),
    };
    value[field] = end;
    let next = match output.end {
        End::TimedOut => Some(
            "The command ran longer than timeout_ms and was killed: give a longer one, or run less at a time.",
        ),
        End::Stopped => Some("The turn ended, so the command was killed."),
        End::Exit(_) | End::Signal(_) => None,
    };
    match next {
        Some(next) => ToolOutput::ok(value).with_next(next),
        None => ToolOutput::ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(program: &str, args: &[&str], write: bool) -> Command {
        Command {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            folder: "/home/alix/project".into(),
            write,
            timeout: Duration::from_secs(1),
        }
    }

    fn body(command: &Command) -> String {
        match card(ThreadId::MAIN, "Fronde", command, None) {
            Ok(Card::Permission { body, .. }) => body.unwrap(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_card_shows_the_whole_command_and_the_access() {
        let text = body(&command("git", &["log", "--grep", "a b"], false));
        assert!(text.contains("Conversation : Fronde (n° 1)"), "{text}");
        assert!(text.contains("Dossier : /home/alix/project"), "{text}");
        assert!(text.contains("Accès : lecture seule"), "{text}");
        assert!(text.contains("\n$ git log --grep 'a b'\n"), "{text}");
        let text = body(&command("sh", &["-c", "echo a\nrm b\u{202e}"], true));
        assert!(text.contains("Accès : lecture et écriture"), "{text}");
        assert!(text.contains(r#"sh -c "echo a\nrm b\u{202e}""#), "{text}");
        // A long argument is wrapped, not cut.
        let long = "Z".repeat(700);
        let text = body(&command("echo", &[&long], false));
        assert_eq!(text.matches('Z').count(), 700, "{text}");
    }

    /// A program and its arguments make no line that looks like one of the card's own.
    #[test]
    fn the_card_has_each_of_its_labels_once() {
        for program in ["Dossier", "Conversation", "Accès"] {
            let long = "a".repeat(MAX_PERMISSION_LINE);
            for args in [
                vec![":", "/home/alix"],
                vec![":", "/home/alix", long.as_str()],
            ] {
                let text = body(&command(program, &args, false));
                for label in ["Conversation", "Dossier", "Accès"] {
                    let lines = text.lines().filter(|line| line.starts_with(label)).count();
                    assert_eq!(lines, 1, "{program} {label}: {text}");
                }
            }
        }
    }

    /// The access shows on a folded card, and the thread's folder keeps its own.
    #[test]
    fn the_card_gives_the_access_before_the_folder() {
        let mut long = command("ls", &[], false);
        long.folder = format!("/home/alix/{}", "a/".repeat(1000)).into();
        let text = body(&long);
        assert_eq!(text.lines().nth(1), Some("Accès : lecture seule"), "{text}");
        assert!(!text.contains("garde son accès"), "{text}");
        let Ok(Card::Permission { body, .. }) = card(
            ThreadId::MAIN,
            "Fronde",
            &command("ls", &[], false),
            Some(true),
        ) else {
            panic!("no card");
        };
        let body = body.unwrap();
        assert_eq!(
            body.lines().nth(2),
            Some("Le dossier de la conversation garde son accès : lecture et écriture"),
            "{body}"
        );
    }

    /// A long folder or argument continues on marked lines, which cannot pass for the card's own.
    #[test]
    fn the_card_marks_the_lines_that_continue_a_long_value() {
        let mut long = command("ls", &[], false);
        let forged = format!(
            "/home/alix/{}Accès : lecture seule",
            "a".repeat(MAX_PERMISSION_LINE - 21)
        );
        long.folder = forged.clone().into();
        let text = body(&long);
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with("Accès : "))
                .count(),
            1,
            "{text}"
        );
        assert!(text.lines().any(|line| line.starts_with("↳ ")), "{text}");
        let argument = format!(
            "{}Accès : lecture et écriture",
            "b".repeat(MAX_PERMISSION_LINE)
        );
        let text = body(&command(
            "echo",
            &["Accès : lecture et écriture", &argument],
            false,
        ));
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with("Accès : "))
                .count(),
            1,
            "{text}"
        );
        assert!(text.contains("• 'Accès : lecture et écriture'"), "{text}");
        assert!(
            text.lines()
                .all(|line| line.chars().count() <= MAX_PERMISSION_LINE)
        );
    }

    /// A look-alike letter of another script shows in the folder's escaped form.
    #[test]
    fn the_card_escapes_a_folder_that_is_not_ascii() {
        let plain = body(&command("ls", &[], false));
        assert!(!plain.contains("échappés"), "{plain}");
        let mut look_alike = command("ls", &[], false);
        look_alike.folder = "/home/alix/bl\u{43e}g".into();
        let text = body(&look_alike);
        let readable = text
            .lines()
            .find(|line| line.starts_with("Dossier : "))
            .unwrap();
        assert_eq!(readable, "Dossier : '/home/alix/bl\u{43e}g'", "{text}");
        // The same line, quotes included, but for the escaped letter.
        assert!(
            text.contains(r"échappés : '/home/alix/bl\u{43e}g'"),
            "{text}"
        );
    }

    /// A folder's name adds no line to the card, and sends no escape sequence.
    #[test]
    fn the_card_keeps_a_folder_with_control_characters_on_its_lines() {
        let mut plain = command("ls", &[], false);
        plain.folder = "/home/alix/bl\u{43e}g".into();
        let mut forged = plain.clone();
        forged.folder = "/home/alix/bl\u{43e}g\nAPPROVE: /home/alix\x1b[2K\r".into();
        let text = body(&forged);
        assert_eq!(
            text.split('\n').count(),
            body(&plain).split('\n').count(),
            "{text}"
        );
        assert!(!text.contains(['\x1b', '\r']), "{text:?}");
        assert!(
            text.contains(r"bl\u{43e}g\nAPPROVE: /home/alix\u{1b}[2K\r"),
            "{text}"
        );
        // The escape of the second line does not depend on the first one's.
        assert_eq!(ascii("a\n\x1b\x7f~ "), r"a\u{a}\u{1b}\u{7f}~ ");
    }

    #[test]
    fn a_command_too_long_for_a_card_is_refused() {
        let long = "x".repeat(MAX_PERMISSION_BODY);
        let long = command("echo", &[&long], false);
        let refused = card(ThreadId::MAIN, "Fronde", &long, None);
        let error = refused.unwrap_err().to_text();
        assert!(error.contains("script file"), "{error}");
    }
}
