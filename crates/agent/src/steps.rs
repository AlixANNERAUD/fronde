//! What the log keeps of the agent's turn: its reply, its tool calls and its thinking.
//!
//! All of it comes from the agent, which may have read it anywhere, and is kept on disk. So each
//! text loses the secrets that Fronde holds ([`crate::redact`]), shows its hidden characters and
//! is cut to a cap before it leaves this module.
//!
//! The reply passes here too, to lose the secrets; nothing else of it changes. A reply and
//! thinking arrive in chunks that can split a secret. So the end of each that may be the start
//! of one stays back, whatever comes between, until its next chunk or the end of the turn.
//!
//! An adapter describes a tool call over several updates: this keeps what they said until the
//! call ends. Command output comes in `_meta`, as the adapters send it to a client that
//! advertises `terminal_output`.

use crate::acp::AgentEvent;
use crate::permission::tool_kind;
use crate::redact::{Held, Needles};
use agent_client_protocol::v1::schema::{
    ContentBlock, ContentChunk, Meta, SessionUpdate, ToolCallContent, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields,
};
use fronde_protocol::text::{Notes, block, block_around, line, readable};
use fronde_protocol::{
    MAX_TOOL_COMMAND, MAX_TOOL_COMMAND_LINE, MAX_TOOL_FILES, MAX_TOOL_OUTPUT, MAX_TOOL_OUTPUT_LINE,
    MAX_TOOL_PATH, MAX_TOOL_TITLE, MAX_TURN_THOUGHT, ToolDetail, ToolFile, ToolKind,
};
use secrecy::SecretString;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The bytes of a command's output kept from its start, and as many from its end, while it runs.
const OUTPUT_KEPT: usize = 64 * 1024;

pub(crate) struct Steps {
    /// The tokens given to the agent, each with what replaces it.
    given: Vec<(SecretString, &'static str)>,
    held: Held,
    turn: Mutex<Turn>,
}

#[derive(Default)]
struct Turn {
    /// The tool calls not finished yet, by id.
    calls: HashMap<String, Call>,
    /// Characters of thinking logged.
    thought: usize,
    /// The cap cut the thinking: no more follows.
    thought_cut: bool,
    /// The end of the thinking not logged yet: it may be the start of a secret.
    thinking: String,
    /// The end of the reply not logged yet, for the same reason.
    reply: String,
    /// The last chunk of the two was one of the reply.
    replied_last: bool,
    /// The values met this turn that nothing may show.
    needles: Needles,
}

#[derive(Default)]
struct Call {
    fields: ToolCallUpdateFields,
    /// The content that says what the call gave: an update's, or the call's own when it came
    /// finished. A running call's own content says what it is about to do.
    result: Option<Vec<ToolCallContent>>,
    /// The terminal output the updates carried.
    output: Output,
    exit: Option<i32>,
    /// The title and detail last reported, once the call was reported.
    shown: Option<(String, ToolDetail)>,
}

/// The start and the end of an output of any length.
#[derive(Default)]
struct Output {
    head: String,
    tail: String,
    /// Characters dropped between the two.
    missing: usize,
}

impl Output {
    fn push(&mut self, mut text: &str) {
        if self.tail.is_empty() && self.head.len() < OUTPUT_KEPT {
            let room = text.floor_char_boundary(OUTPUT_KEPT - self.head.len());
            self.head.push_str(&text[..room]);
            text = &text[room..];
        }
        self.tail.push_str(text);
        if self.tail.len() > 2 * OUTPUT_KEPT {
            let cut = self.tail.ceil_char_boundary(self.tail.len() - OUTPUT_KEPT);
            self.missing += self.tail[..cut].chars().count();
            self.tail.drain(..cut);
        }
    }

    fn is_empty(&self) -> bool {
        self.head.is_empty() && self.tail.is_empty()
    }
}

impl Steps {
    /// `hub_token` and `sign_in_token` are what the agent got, `held` what Fronde holds besides:
    /// nothing the agent says, thinks or says about a tool may put them in the log.
    pub(crate) fn new(
        hub_token: SecretString,
        sign_in_token: Option<SecretString>,
        held: Held,
    ) -> Self {
        let sign_in = sign_in_token.map(|token| (token, "<sign-in token>"));
        Self {
            given: std::iter::once((hub_token, "<hub token>"))
                .chain(sign_in)
                .collect(),
            held,
            turn: Mutex::default(),
        }
    }

    /// More secrets that the agent got at its start.
    pub(crate) fn also_given(mut self, secrets: Vec<SecretString>) -> Self {
        let secrets = secrets.into_iter().map(|secret| (secret, "<secret>"));
        self.given.extend(secrets);
        self
    }

    fn turn(&self) -> MutexGuard<'_, Turn> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets the last turn.
    pub(crate) fn start_turn(&self) {
        *self.turn() = Turn::default();
    }

    /// The values that nothing may show now, for what leaves outside this module: cards and
    /// errors.
    pub(crate) fn needles(&self) -> Needles {
        let mut turn = self.turn();
        turn.needles.collect(&self.given, &self.held);
        turn.needles.clone()
    }

    /// What is left of the turn's thinking and reply, in the order of their last chunks.
    pub(crate) fn end_turn(&self) -> Vec<AgentEvent> {
        let mut turn = self.turn();
        turn.needles.collect(&self.given, &self.held);
        let thinking = std::mem::take(&mut turn.thinking);
        let thinking = turn.needles.redact(&thinking);
        let reply = std::mem::take(&mut turn.reply);
        let reply = turn.needles.redact(&reply);
        let thinking = thought_event(&mut turn, &thinking);
        let reply = text_event(reply);
        let ends = if turn.replied_last {
            [thinking, reply]
        } else {
            [reply, thinking]
        };
        ends.into_iter().flatten().collect()
    }

    /// What an update of the session adds to the turn.
    pub(crate) fn events(&self, update: SessionUpdate) -> Vec<AgentEvent> {
        let mut turn = self.turn();
        // Read at each update: a secret may have been typed since the last one.
        turn.needles.collect(&self.given, &self.held);
        match update {
            SessionUpdate::AgentThoughtChunk(ContentChunk {
                content: ContentBlock::Text(text),
                ..
            }) => thought(&mut turn, &text.text).into_iter().collect(),
            SessionUpdate::AgentMessageChunk(ContentChunk {
                content: ContentBlock::Text(text),
                ..
            }) => reply(&mut turn, &text.text).into_iter().collect(),
            SessionUpdate::ToolCall(call) => {
                let meta = call.meta.clone();
                let update = ToolCallUpdate::from(call);
                self.tool(
                    &mut turn,
                    update.tool_call_id.0.to_string(),
                    update.fields,
                    meta,
                    true,
                )
            }
            SessionUpdate::ToolCallUpdate(update) => self.tool(
                &mut turn,
                update.tool_call_id.0.to_string(),
                update.fields,
                update.meta,
                false,
            ),
            _ => Vec::new(),
        }
    }

    /// `created`: the update is the call itself, which reports it.
    fn tool(
        &self,
        turn: &mut Turn,
        id: String,
        fields: ToolCallUpdateFields,
        meta: Option<Meta>,
        created: bool,
    ) -> Vec<AgentEvent> {
        let finished = finished(fields.status);
        let Turn { calls, needles, .. } = turn;
        let call = calls.entry(id.clone()).or_default();
        if (!created || finished.is_some()) && fields.content.is_some() {
            call.result.clone_from(&fields.content);
        }
        merge(&mut call.fields, fields);
        if let Some(meta) = &meta {
            // `terminal_output_delta` from a client that appends: the same chunks.
            for key in ["terminal_output", "terminal_output_delta"] {
                if let Some(data) = meta.get(key).and_then(|v| v.get("data")?.as_str()) {
                    call.output.push(data);
                }
            }
            if let Some(code) = meta.get("terminal_exit").and_then(|v| v.get("exit_code")) {
                call.exit = code.as_i64().and_then(|code| i32::try_from(code).ok());
            }
        }

        let mut events = Vec::new();
        let (title, mut detail) = describe(needles, call);
        let now = Some((title.clone(), detail.clone()));
        if call.shown.is_none() {
            // An update of a call never announced reports nothing until it ends.
            if created {
                call.shown = now;
                events.push(AgentEvent::ToolStarted {
                    id: id.clone(),
                    title: title.clone(),
                    detail: detail.clone(),
                });
            }
        } else if finished.is_none() && call.shown != now {
            call.shown = now;
            events.push(AgentEvent::ToolUpdated {
                id: id.clone(),
                title: title.clone(),
                detail: detail.clone(),
            });
        }
        if let Some(ok) = finished {
            if detail.kind == Some(ToolKind::Execute) {
                detail.output = output(needles, call);
                detail.exit = call.exit.or_else(|| {
                    let code = call.fields.raw_output.as_ref()?.get("exit_code")?;
                    i32::try_from(code.as_i64()?).ok()
                });
            }
            calls.remove(&id);
            events.push(AgentEvent::ToolFinished {
                id,
                ok,
                title,
                detail,
            });
        }
        events
    }
}

/// `text` with each line break as one line feed: a carriage return would hide the text before
/// it, and split a secret that has one.
fn newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// One chunk of thinking: all of it that cannot be the start of a secret.
fn thought(turn: &mut Turn, text: &str) -> Option<AgentEvent> {
    if turn.thought_cut {
        return None;
    }
    turn.replied_last = false;
    turn.thinking.push_str(&newlines(text));
    let ready = turn.needles.ready(&mut turn.thinking);
    thought_event(turn, &ready)
}

/// One chunk of the reply: all of it that cannot be the start of a secret.
fn reply(turn: &mut Turn, text: &str) -> Option<AgentEvent> {
    turn.replied_last = true;
    turn.reply.push_str(&newlines(text));
    text_event(turn.needles.ready(&mut turn.reply))
}

fn text_event(text: String) -> Option<AgentEvent> {
    (!text.is_empty()).then_some(AgentEvent::Text(text))
}

/// `text`, without secrets, as the turn's cap lets it through. The cap's last character is kept
/// for the mark that says the thinking was cut.
fn thought_event(turn: &mut Turn, text: &str) -> Option<AgentEvent> {
    if turn.thought_cut || text.is_empty() {
        return None;
    }
    let room = (MAX_TURN_THOUGHT - 1).saturating_sub(turn.thought);
    let (mut text, truncated) = readable(text, room);
    if truncated {
        text.push('…');
        turn.thought_cut = true;
    }
    turn.thought += text.chars().count();
    Some(AgentEvent::Thought { text, truncated })
}

/// The call's title and what it does; its output and exit status come once it ended.
fn describe(needles: &Needles, call: &Call) -> (String, ToolDetail) {
    let fields = &call.fields;
    let mut notes = Notes::default();
    let title = fields.title.as_deref().unwrap_or_default();
    let title = line(&needles.redact(title), MAX_TOOL_TITLE, &mut notes);
    // `other` is what a call without a kind has: nothing to say.
    let kind = fields
        .kind
        .map(tool_kind)
        .filter(|kind| *kind != ToolKind::Other);
    let command = (kind == Some(ToolKind::Execute))
        .then(|| command_line(fields.raw_input.as_ref()?))
        .flatten()
        .map(|command| {
            block(
                &needles.redact(&command),
                MAX_TOOL_COMMAND_LINE,
                MAX_TOOL_COMMAND,
                &mut notes,
            )
        })
        .filter(|command| !command.is_empty());
    let located = fields.locations.iter().flatten().map(|location| {
        let path = location.path.display().to_string();
        (path, location.line)
    });
    let changed = fields
        .content
        .iter()
        .flatten()
        .filter_map(|content| match content {
            ToolCallContent::Diff(diff) => Some((diff.path.display().to_string(), None)),
            _ => None,
        });
    let mut files: Vec<ToolFile> = Vec::new();
    for (path, at) in located.chain(changed) {
        let path = line(&needles.redact(&path), MAX_TOOL_PATH, &mut notes);
        if !path.is_empty()
            && files.len() < MAX_TOOL_FILES
            && !files.iter().any(|file| file.path == path)
        {
            files.push(ToolFile { path, line: at });
        }
    }
    let detail = ToolDetail {
        kind,
        command,
        files,
        output: None,
        exit: None,
    };
    (title, detail)
}

/// The excerpt of what a command printed: its terminal output, else the text or the raw
/// output of its result, as an adapter without terminals sends it.
fn output(needles: &Needles, call: &Call) -> Option<String> {
    let mut other = Output::default();
    let output = if call.output.is_empty() {
        let texts: Vec<&str> = call
            .result
            .iter()
            .flatten()
            .filter_map(|content| match content {
                ToolCallContent::Content(content) => match &content.content {
                    ContentBlock::Text(text) => Some(text.text.as_str()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        if texts.is_empty() {
            if let Some(raw) = call.fields.raw_output.as_ref() {
                raw_text(raw, &mut other);
            }
        } else {
            other.push(&texts.join("\n"));
        }
        &other
    } else {
        &call.output
    };
    let clean = |text: &str| {
        let text = anstream::adapter::strip_str(text).to_string();
        // A progress bar redraws its line with a carriage return.
        needles.redact(&text.replace("\r\n", "\n").replace('\r', "\n"))
    };
    let mut notes = Notes::default();
    let excerpt = if output.missing == 0 {
        let whole = clean(&format!("{}{}", output.head, output.tail));
        block(&whole, MAX_TOOL_OUTPUT_LINE, MAX_TOOL_OUTPUT, &mut notes)
    } else {
        block_around(
            &clean(&output.head),
            &clean(&output.tail),
            output.missing,
            MAX_TOOL_OUTPUT_LINE,
            MAX_TOOL_OUTPUT,
            &mut notes,
        )
    };
    (!excerpt.is_empty()).then_some(excerpt)
}

/// The command of a tool call's input: Claude and Codex give a `command` string; a list of words
/// is joined.
fn command_line(input: &Value) -> Option<String> {
    match input.get("command")? {
        Value::String(command) => Some(command.clone()),
        Value::Array(words) => {
            let words: Option<Vec<&str>> = words.iter().map(Value::as_str).collect();
            Some(words?.join(" "))
        }
        _ => None,
    }
}

/// The text of a raw output: itself, or its fields that hold what was printed.
fn raw_text(raw: &Value, output: &mut Output) {
    if let Some(text) = raw.as_str() {
        output.push(text);
        return;
    }
    for key in [
        "output",
        "formatted_output",
        "aggregated_output",
        "stdout",
        "stderr",
    ] {
        if let Some(text) = raw.get(key).and_then(Value::as_str) {
            output.push(text);
        }
    }
}

/// Applies the fields an update sets over those known: ACP updates replace what they name.
pub(crate) fn merge(known: &mut ToolCallUpdateFields, update: ToolCallUpdateFields) {
    let ToolCallUpdateFields {
        kind,
        status,
        title,
        name,
        content,
        locations,
        raw_input,
        raw_output,
        ..
    } = update;
    known.kind = kind.or(known.kind);
    known.status = status.or(known.status);
    known.title = title.or(known.title.take());
    known.name = name.or(known.name.take());
    known.content = content.or(known.content.take());
    known.locations = locations.or(known.locations.take());
    known.raw_input = raw_input.or(known.raw_input.take());
    known.raw_output = raw_output.or(known.raw_output.take());
}

/// Whether a tool call succeeded, once it is over.
pub(crate) fn finished(status: Option<ToolCallStatus>) -> Option<bool> {
    match status? {
        ToolCallStatus::Completed => Some(true),
        ToolCallStatus::Failed => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::v1::schema::{
        Diff, TextContent, ToolCall, ToolCallLocation, ToolKind as Acp,
    };
    use serde_json::json;

    fn steps() -> Steps {
        let held = Held::default();
        Steps::new("hub-canary".into(), Some("sign-in-canary".into()), held)
    }

    fn thought(text: &str) -> SessionUpdate {
        SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            text,
        ))))
    }

    fn message(text: &str) -> SessionUpdate {
        SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(TextContent::new(
            text,
        ))))
    }

    /// The text of the thoughts and replies among `events`.
    fn said(events: &[AgentEvent]) -> Vec<&str> {
        events
            .iter()
            .map(|event| match event {
                AgentEvent::Thought { text, .. } | AgentEvent::Text(text) => text.as_str(),
                other => panic!("not said: {other:?}"),
            })
            .collect()
    }

    fn meta(value: Value) -> Meta {
        value.as_object().expect("an object").clone()
    }

    fn update(id: &str, fields: ToolCallUpdateFields) -> SessionUpdate {
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(id.to_owned(), fields))
    }

    fn output_chunk(id: &str, data: &str) -> SessionUpdate {
        let call = ToolCallUpdate::new(id.to_owned(), ToolCallUpdateFields::new()).meta(meta(
            json!({"terminal_output": {"terminal_id": id, "data": data}}),
        ));
        SessionUpdate::ToolCallUpdate(call)
    }

    fn exit(id: &str, status: ToolCallStatus, code: i32) -> SessionUpdate {
        let call = ToolCallUpdate::new(id.to_owned(), ToolCallUpdateFields::new().status(status))
            .meta(meta(
                json!({"terminal_exit": {"terminal_id": id, "exit_code": code, "signal": null}}),
            ));
        SessionUpdate::ToolCallUpdate(call)
    }

    /// The detail and title of the one event that finishes a call.
    fn finished_call(events: &[AgentEvent]) -> (&str, &ToolDetail) {
        match events {
            [AgentEvent::ToolFinished { title, detail, .. }] => (title, detail),
            other => panic!("not one finished call: {other:?}"),
        }
    }

    /// As the Claude adapter reports `Bash`: the command comes after the call is announced,
    /// the output and the exit status in `_meta`.
    #[test]
    fn a_command_keeps_its_line_output_and_exit_status() {
        let steps = steps();
        let announced = steps.events(SessionUpdate::ToolCall(
            ToolCall::new("t", "Terminal")
                .kind(Acp::Execute)
                .content(vec![ToolCallContent::from("Liste le dossier")]),
        ));
        assert!(
            matches!(&announced[..], [AgentEvent::ToolStarted { title, detail, .. }]
                if title == "Terminal" && detail.command.is_none()),
            "{announced:?}"
        );
        let input = ToolCallUpdateFields::new()
            .title("ls".to_owned())
            .raw_input(json!({"command": "ls"}));
        let refined = steps.events(update("t", input.clone()));
        assert!(
            matches!(&refined[..], [AgentEvent::ToolUpdated { title, detail, .. }]
                if title == "ls" && detail.command.as_deref() == Some("ls")),
            "{refined:?}"
        );
        // The same again says nothing new.
        assert_eq!(steps.events(update("t", input)), []);
        assert_eq!(
            steps.events(output_chunk("t", "\u{1b}[32mCargo.toml\u{1b}[0m\n")),
            []
        );
        assert_eq!(steps.events(output_chunk("t", "src\r\n")), []);
        let done = steps.events(exit("t", ToolCallStatus::Failed, 2));
        let (title, detail) = finished_call(&done);
        assert_eq!(title, "ls");
        assert_eq!(detail.kind, Some(ToolKind::Execute));
        assert_eq!(detail.command.as_deref(), Some("ls"));
        assert_eq!(detail.output.as_deref(), Some("Cargo.toml\nsrc"));
        assert_eq!(detail.exit, Some(2));
    }

    #[test]
    fn a_long_output_keeps_its_start_and_its_end() {
        let steps = steps();
        steps.events(SessionUpdate::ToolCall(
            ToolCall::new("t", "seq").kind(Acp::Execute),
        ));
        for number in 0..40_000 {
            steps.events(output_chunk("t", &format!("ligne {number}\n")));
        }
        let done = steps.events(exit("t", ToolCallStatus::Completed, 0));
        let output = finished_call(&done).1.output.clone().expect("an output");
        assert!(
            output.chars().count() <= MAX_TOOL_OUTPUT,
            "{}",
            output.len()
        );
        assert!(output.starts_with("ligne 0\n"), "{output}");
        assert!(output.ends_with("ligne 39999"), "{output}");
        // The marker counts what was lost while the command ran too.
        let omitted: usize = output
            .split_once("[… ")
            .and_then(|(_, rest)| rest.split_once(' '))
            .and_then(|(count, _)| count.parse().ok())
            .expect("a marker");
        let printed: usize = (0..40_000).map(|n| format!("ligne {n}\n").len()).sum();
        assert!(
            printed - omitted <= MAX_TOOL_OUTPUT + 100,
            "{omitted} of {printed}"
        );
    }

    #[test]
    fn the_secrets_given_to_the_agent_never_come_out() {
        let steps = steps();
        let command = "curl -H 'Bearer hub-canary' https://sign-in-canary.example";
        let started = steps.events(SessionUpdate::ToolCall(
            ToolCall::new("t", command)
                .kind(Acp::Execute)
                .raw_input(json!({"command": command}))
                .locations(vec![ToolCallLocation::new("/work/hub-canary")]),
        ));
        // Split between two chunks of output.
        steps.events(output_chunk("t", "token=hub-"));
        steps.events(output_chunk("t", "canary and sign-in-canary"));
        let done = steps.events(exit("t", ToolCallStatus::Completed, 0));
        let thinking = steps.events(thought("Le jeton est hub-canary."));
        let all = format!("{started:?}{done:?}{thinking:?}");
        assert!(!all.contains("canary"), "{all}");
        assert!(all.contains("<hub token>"), "{all}");
        assert!(all.contains("<sign-in token>"), "{all}");
    }

    /// Without terminal output, the text or the raw output of the result.
    #[test]
    fn a_command_without_a_terminal_keeps_its_result() {
        let steps = steps();
        for (id, fields) in [
            (
                "a",
                ToolCallUpdateFields::new().content(vec![ToolCallContent::from("du texte")]),
            ),
            (
                "b",
                ToolCallUpdateFields::new()
                    .raw_output(json!({"stdout": "du texte", "exit_code": 3})),
            ),
        ] {
            steps.events(SessionUpdate::ToolCall(
                ToolCall::new(id, "cmd").kind(Acp::Execute),
            ));
            let done = steps.events(update(id, fields.status(ToolCallStatus::Completed)));
            let detail = finished_call(&done).1;
            assert_eq!(detail.output.as_deref(), Some("du texte"), "{id}");
            assert_eq!(detail.exit, (id == "b").then_some(3), "{id}");
        }
    }

    #[test]
    fn other_calls_keep_their_kind_and_files_but_no_output() {
        let steps = steps();
        let diff = Diff::new("/work/b.rs", "new");
        let started = steps.events(SessionUpdate::ToolCall(
            ToolCall::new("t", "Edit \u{202e}a.rs")
                .kind(Acp::Edit)
                .locations(vec![ToolCallLocation::new("/work/a.rs").line(3)])
                .content(vec![ToolCallContent::Diff(diff)]),
        ));
        assert!(
            matches!(&started[..], [AgentEvent::ToolStarted { title, .. }]
                if title == "Edit \u{fffd}a.rs"),
            "{started:?}"
        );
        let done = steps.events(update(
            "t",
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .raw_output(json!("le contenu du fichier")),
        ));
        let detail = finished_call(&done).1;
        assert_eq!(detail.kind, Some(ToolKind::Edit));
        assert_eq!(
            detail.files,
            [
                ToolFile {
                    path: "/work/a.rs".into(),
                    line: Some(3)
                },
                ToolFile {
                    path: "/work/b.rs".into(),
                    line: None
                },
            ]
        );
        assert_eq!(detail.output, None);
    }

    /// No empty thought: a chunk that fills the cap leaves room for the mark of the cut.
    #[test]
    fn thinking_that_just_fits_is_marked_cut_only_if_more_comes() {
        let steps = steps();
        let chunk = "x".repeat(MAX_TURN_THOUGHT - 1);
        assert!(matches!(
            &steps.events(thought(&chunk))[..],
            [AgentEvent::Thought {
                truncated: false,
                ..
            }]
        ));
        assert_eq!(
            steps.events(thought("y")),
            [AgentEvent::Thought {
                text: "…".into(),
                truncated: true
            }]
        );
    }

    #[test]
    fn a_secret_split_between_two_chunks_of_thinking_never_shows() {
        let steps = steps();
        let mut events = steps.events(thought("Le jeton est hub-"));
        events.extend(steps.events(thought("canary, voilà ; hub")));
        events.extend(steps.events(update("t", ToolCallUpdateFields::new())));
        events.extend(steps.end_turn());
        let texts: Vec<&str> = events
            .iter()
            .map(|event| match event {
                AgentEvent::Thought { text, .. } => text.as_str(),
                other => panic!("not a thought: {other:?}"),
            })
            .collect();
        // What could have been the start of the token comes once it cannot be.
        assert_eq!(texts, ["Le jeton est ", "<hub token>, voilà ; ", "hub"]);
    }

    /// A tool call between two chunks does not release the start of a secret.
    #[test]
    fn a_secret_split_around_a_tool_call_never_shows() {
        let thinking = thought as fn(&str) -> SessionUpdate;
        for chunk in [thinking, message] {
            let steps = steps();
            let mut events = steps.events(chunk("Le jeton est hub-"));
            events.extend(steps.events(update("t", ToolCallUpdateFields::new())));
            events.extend(steps.events(chunk("canary.")));
            events.extend(steps.end_turn());
            assert_eq!(said(&events), ["Le jeton est ", "<hub token>."]);
        }
    }

    #[test]
    fn a_secret_split_in_the_reply_never_shows() {
        let steps = steps();
        let mut events = steps.events(message("Le jeton est hub-"));
        events.extend(steps.events(thought("Je le dis.")));
        events.extend(steps.events(message("canary, puis sign-in-")));
        events.extend(steps.events(message("canary et hub")));
        events.extend(steps.end_turn());
        assert_eq!(
            said(&events),
            [
                "Le jeton est ",
                "Je le dis.",
                "<hub token>, puis ",
                "<sign-in token> et ",
                "hub"
            ]
        );
    }

    #[test]
    fn a_lone_carriage_return_is_a_line_break() {
        for chunk in [thought as fn(&str) -> SessionUpdate, message] {
            let events = steps().events(chunk("un\r\ndeux\rtrois."));
            assert_eq!(said(&events), ["un\ndeux\ntrois."]);
        }
    }

    /// The ends held back come out in the order of their last chunks.
    #[test]
    fn what_was_held_back_comes_out_in_order() {
        let thinking = thought as fn(&str) -> SessionUpdate;
        let replying = message as fn(&str) -> SessionUpdate;
        for (first, second) in [(thinking, replying), (replying, thinking)] {
            let steps = steps();
            steps.events(first("un hub-"));
            steps.events(second("deux sign-"));
            assert_eq!(said(&steps.end_turn()), ["hub-", "sign-"]);
        }
    }

    #[tokio::test]
    async fn a_turn_keeps_a_capped_amount_of_thinking() {
        let steps = steps();
        let chunk = "x".repeat(MAX_TURN_THOUGHT - 10);
        assert!(matches!(
            &steps.events(thought(&chunk))[..],
            [AgentEvent::Thought {
                truncated: false,
                ..
            }]
        ));
        assert!(matches!(
            &steps.events(thought(&chunk))[..],
            [AgentEvent::Thought { text, truncated: true }]
                if text.chars().count() == 9 + 1 && text.ends_with('…')
        ));
        assert_eq!(steps.events(thought("encore")), []);
        steps.start_turn();
        assert_eq!(
            steps.events(thought("encore")),
            [AgentEvent::Thought {
                text: "encore".into(),
                truncated: false
            }]
        );
    }
}
