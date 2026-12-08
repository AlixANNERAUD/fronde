//! Show the exact lines a proposal changes before writing anything.

use super::{MemoryFile, tools::MemoryTools};
use crate::skills;
use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool_with_context};
use crate::user::{Asking, NotShown, check_asker};
use fronde_protocol::request::{Card, Response};
use fronde_requests::{Ask, Caller, Resolution};
use serde::Deserialize;
use serde_json::json;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Deserialize, schemars::JsonSchema)]
struct MemoryProposal {
    file: MemoryFile,
    #[serde(flatten)]
    edit: MemoryEdit,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case")]
enum MemoryEdit {
    Add {
        text: String,
    },
    Replace {
        /// Exact text to find once in the file.
        old: String,
        /// Replacement text. Use an empty string to remove the whole line.
        new: String,
    },
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SkillProposal {
    /// Name of the skill directory.
    name: String,
    /// Full text of SKILL.md.
    content: String,
}

pub(super) fn tools(memory: Arc<MemoryTools>, asking: Asking, skills: PathBuf) -> [Tool; 2] {
    let memory_asking = asking.clone();
    [
        typed_tool_with_context(
            "memory_propose",
            "Propose a memory change for the owner to approve. Use this for facts derived from work or outside sources.",
            false,
            move |context, proposal: MemoryProposal| {
                let (memory, asking) = (memory.clone(), memory_asking.clone());
                async move { propose_memory(&memory, &asking, &context, proposal).await }
            },
        ),
        typed_tool_with_context(
            "skill_propose",
            "Propose a new or revised SKILL.md for the owner to approve.",
            false,
            move |context, proposal: SkillProposal| {
                let (skills, asking) = (skills.clone(), asking.clone());
                async move { propose_skill(skills, &asking, &context, proposal).await }
            },
        ),
    ]
}

async fn propose_memory(
    memory: &MemoryTools,
    asking: &Asking,
    context: &CallContext,
    proposal: MemoryProposal,
) -> ToolOutput {
    let file = proposal.file;
    let planned = match proposal.edit {
        MemoryEdit::Add { text } => memory.store.plan_add(file, &text, chrono::Utc::now()),
        MemoryEdit::Replace { old, new } => memory.store.plan_replace(file, &old, &new),
    };
    let change = match planned {
        Ok(change) => change,
        Err(error) => {
            return ToolOutput::error(format!("{error}. Check the file and proposal text."));
        }
    };
    let name = change
        .path
        .strip_prefix(memory.store.dir())
        .expect("memory file is inside the store")
        .to_string_lossy()
        .replace('\\', "/");
    if let Err(output) = approve(asking, context, &name, &change.before, &change.after).await {
        return output;
    }
    let _guard = memory.writing.lock().await;
    match memory.store.apply(change).await {
        Ok(path) => {
            let mut output = memory.after_write(file, path, "approve change to").await;
            output.value["status"] = json!("applied");
            output
        }
        Err(error) => ToolOutput::error(format!("{error}. Check the file before you retry.")),
    }
}

async fn propose_skill(
    root: PathBuf,
    asking: &Asking,
    context: &CallContext,
    proposal: SkillProposal,
) -> ToolOutput {
    let change = match tokio::task::spawn_blocking(move || {
        skills::Change::plan(root, &proposal.name, &proposal.content)
    })
    .await
    {
        Ok(Ok(change)) => change,
        Ok(Err(error)) => {
            return ToolOutput::error(format!("{error:#}. Check the skill and try again."));
        }
        Err(_) => return ToolOutput::error("Cannot read the skill. Check the node and try again."),
    };
    let name = format!("skills/{}", change.relative);
    if let Err(output) = approve(
        asking,
        context,
        &name,
        change.before.as_deref().unwrap_or_default(),
        &change.after,
    )
    .await
    {
        return output;
    }
    match tokio::task::spawn_blocking(move || change.apply()).await {
        Ok(Ok(())) => ToolOutput::ok(json!({"status": "applied", "file": name})),
        Ok(Err(error)) => ToolOutput::error(format!("{error:#}. Check the skills repository.")),
        Err(_) => ToolOutput::error(
            "Cannot apply the skill. Check the skills repository before you retry.",
        ),
    }
}

async fn approve(
    asking: &Asking,
    context: &CallContext,
    file: &str,
    before: &str,
    after: &str,
) -> Result<(), ToolOutput> {
    check_asker(&context.caller).map_err(ToolOutput::error)?;
    if matches!(context.caller, Caller::Thread(_)) && context.turn.is_none() {
        return Err(ToolOutput::error("start a turn before you make a proposal"));
    }
    if before == after {
        return Err(ToolOutput::error(
            "The proposal makes no change. Check the current file.",
        ));
    }
    let card = Card::Form {
        message: difference(file, before, after),
        fields: Vec::new(),
        submit: Some("Approuver".into()),
        truncated: false,
        replaced: false,
        during: Vec::new(),
    };
    card.check().map_err(|error| ToolOutput::error(format!(
        "The complete change cannot fit on a card. {error}. Shorten the change or remove hidden characters."
    )))?;
    let ask = Ask {
        topic: context.topic.clone(),
        turn: context.turn,
        caller: context.caller.clone(),
        client_request_id: None,
        card,
        admin_only: false,
        timeout: Duration::from_secs(600),
        tied: true,
        secret_fields: false,
    };
    let waiter = asking
        .open("proposal", context, ask)
        .await
        .map_err(|error| match error {
            NotShown::Refused(message) => ToolOutput::error(message),
            NotShown::TurnOver => ToolOutput::error(
                "The turn ended before the proposal appeared. Propose again in a later turn.",
            ),
            NotShown::Reused(_) | NotShown::Failed => {
                ToolOutput::error("Cannot show the proposal. Check the chat before you try again.")
            }
        })?;
    let id = waiter.id();
    let resolution = tokio::select! {
        biased;
        resolution = waiter.wait() => resolution,
        () = context.cancelled.cancelled() => {
            if let Err(error) = asking.requests.cancel(id).await {
                tracing::error!("cannot cancel proposal {id}: {error:#}");
            }
            Resolution::Cancelled
        }
    };
    let status = match resolution {
        Resolution::Answered(Response::Form { .. }) => return Ok(()),
        Resolution::Declined => "declined",
        Resolution::Expired => "expired",
        _ => "cancelled",
    };
    Err(ToolOutput::ok(json!({"status": status})))
}

fn difference(file: &str, before: &str, after: &str) -> String {
    let mut before: Vec<_> = before.split_inclusive('\n').collect();
    let mut after: Vec<_> = after.split_inclusive('\n').collect();
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(left, right)| left == right)
        .count();
    before.drain(..prefix);
    after.drain(..prefix);
    while before
        .last()
        .zip(after.last())
        .is_some_and(|(left, right)| left == right)
    {
        before.pop();
        after.pop();
    }
    let mut message = format!("{file}\n@@ {} @@\n", prefix + 1);
    for (lines, sign) in [(before, '-'), (after, '+')] {
        for line in lines {
            let text = line
                .strip_suffix("\r\n")
                .or_else(|| line.strip_suffix('\n'))
                .unwrap_or(line);
            let _ = writeln!(message, "{sign}{text}");
            if !line.ends_with('\n') {
                message.push_str("\\ No newline at end of file\n");
            }
        }
    }
    message
}
