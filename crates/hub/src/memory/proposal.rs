//! Show the exact lines a proposal changes before writing anything.

use super::{MemoryFile, tools::MemoryTools};
use crate::skills;
use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool_with_context};
use crate::user::{Asking, NotShown, check_asker};
use chrono::{DateTime, Utc};
use fronde_protocol::request::Card;
use fronde_requests::{Ask, Caller, ProposalHandler, Resolution};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const REVIEW_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const CALL_WINDOW: Duration = Duration::from_secs(600);

#[derive(Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct MemoryProposal {
    file: MemoryFile,
    /// Text to add or the replacement text. Use an empty string to remove a line.
    text: String,
    /// Exact text to find once in the file. Omit to add a line.
    old: Option<String>,
}

#[derive(Deserialize, Serialize)]
enum Change {
    Memory {
        proposal: MemoryProposal,
        planned_at: DateTime<Utc>,
        // Replacements require the exact contents shown during review.
        before: Option<String>,
    },
    Skill(skills::Change),
}

struct Apply {
    memory: Arc<MemoryTools>,
    skills: PathBuf,
}

#[async_trait::async_trait]
impl ProposalHandler for Apply {
    async fn apply(&self, change: Value) -> Result<Value, String> {
        let change = serde_json::from_value(change)
            .map_err(|error| format!("Cannot read the saved proposal: {error}. Propose again."))?;
        match change {
            Change::Memory {
                proposal,
                planned_at,
                before,
            } => {
                let file = proposal.file;
                let _guard = self.memory.writing.lock().await;
                let path = match (proposal.old, before) {
                    (None, None) => {
                        self.memory
                            .store
                            .add(file, &proposal.text, planned_at)
                            .await
                    }
                    (Some(old), Some(before)) => {
                        self.memory
                            .store
                            .apply_replacement(file, &old, &proposal.text, &before)
                            .await
                    }
                    _ => return Err("The saved edit is incomplete. Propose again.".into()),
                }
                .map_err(|error| format!("{error}. Check the file before you retry."))?;
                let mut output = self
                    .memory
                    .after_write(file, path, "approve change to")
                    .await;
                output.value["status"] = json!("applied");
                if let Some(next) = output.next {
                    output.value["next"] = json!(next);
                }
                Ok(output.value)
            }
            Change::Skill(change) => {
                let file = format!("skills/{}", change.relative);
                let root = self.skills.clone();
                tokio::task::spawn_blocking(move || change.apply(&root))
                    .await
                    .map_err(|_| {
                        "Cannot apply the skill. Check the skills repository before you retry."
                            .to_owned()
                    })?
                    .map_err(|error| format!("{error:#}. Check the skills repository."))?;
                Ok(json!({"status": "applied", "file": file}))
            }
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
struct SkillProposal {
    /// Name of the skill directory.
    name: String,
    /// Full text of SKILL.md.
    content: String,
}

pub(super) fn tools(memory: Arc<MemoryTools>, asking: Asking, skills: PathBuf) -> [Tool; 2] {
    asking.requests.set_proposal_handler(Arc::new(Apply {
        memory: memory.clone(),
        skills: skills.clone(),
    }));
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
    let planned_at = Utc::now();
    let planned = match &proposal.old {
        None => memory
            .store
            .plan_add(proposal.file, &proposal.text, planned_at),
        Some(old) => memory
            .store
            .plan_replace(proposal.file, old, &proposal.text),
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
    let before = change.before.replace("\r\n", "\n");
    let after = change.after.replace("\r\n", "\n");
    let change = Change::Memory {
        before: proposal.old.is_some().then_some(change.before),
        proposal,
        planned_at,
    };
    approve(asking, context, &name, &before, &after, change).await
}

async fn propose_skill(
    root: PathBuf,
    asking: &Asking,
    context: &CallContext,
    proposal: SkillProposal,
) -> ToolOutput {
    let change = match tokio::task::spawn_blocking(move || {
        skills::Change::plan(&root, &proposal.name, &proposal.content)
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
    let before = change
        .before
        .as_deref()
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let after = change.after.clone();
    approve(
        asking,
        context,
        &name,
        &before,
        &after,
        Change::Skill(change),
    )
    .await
}

async fn approve(
    asking: &Asking,
    context: &CallContext,
    file: &str,
    before: &str,
    after: &str,
    change: Change,
) -> ToolOutput {
    if let Err(message) = check_asker(&context.caller) {
        return ToolOutput::error(message);
    }
    if matches!(context.caller, Caller::Thread(_)) && context.turn.is_none() {
        return ToolOutput::error("Start a turn before you make a proposal.");
    }
    if before == after {
        return ToolOutput::error("The proposal makes no change. Check the current file.");
    }
    let card = Card::Form {
        message: file.into(),
        body: Some(difference(before, after)),
        fields: Vec::new(),
        submit: Some("Approuver".into()),
        truncated: false,
        replaced: false,
        during: Vec::new(),
    };
    if let Err(error) = card.check() {
        return ToolOutput::error(format!(
            "The complete change cannot fit on a card. {error}. Shorten the change or remove hidden characters."
        ));
    }
    let Ok(payload) = serde_json::to_value(change) else {
        return ToolOutput::error("Cannot save the proposal. Check the file and try again.");
    };
    let ask = Ask {
        topic: context.topic.clone(),
        turn: context.turn,
        caller: context.caller.clone(),
        client_request_id: None,
        card,
        admin_only: false,
        timeout: REVIEW_WINDOW,
        tied: false,
        secret_fields: false,
        proposal: Some(payload),
    };
    let waiter = match asking.open("proposal", context, ask).await {
        Ok(waiter) => waiter,
        Err(NotShown::Refused(message)) => return ToolOutput::error(message),
        Err(NotShown::TurnOver) => {
            return ToolOutput::error(
                "The turn ended before the proposal appeared. Propose again in a later turn.",
            );
        }
        Err(NotShown::Reused(_) | NotShown::Failed) => {
            return ToolOutput::error(
                "Cannot show the proposal. Check the chat before you try again.",
            );
        }
    };
    let id = waiter.id();
    if matches!(context.caller, Caller::Thread(_)) {
        return ToolOutput::ok(json!({"status": "pending", "request": id}));
    }
    let resolution = tokio::select! {
        biased;
        resolution = waiter.wait() => resolution,
        () = context.cancelled.cancelled() => return ToolOutput::ok(json!({"status": "pending", "request": id})),
        () = tokio::time::sleep(CALL_WINDOW) => return ToolOutput::ok(json!({"status": "pending", "request": id})),
    };
    let status = match resolution {
        Resolution::Proposal(Ok(mut value)) => {
            let next = value
                .as_object_mut()
                .and_then(|object| object.remove("next"));
            let output = ToolOutput::ok(value);
            return match next.as_ref().and_then(Value::as_str) {
                Some(next) => output.with_next(next),
                None => output,
            };
        }
        Resolution::Proposal(Err(error)) => return ToolOutput::error(error),
        Resolution::Declined => "declined",
        Resolution::Expired => "expired",
        _ => "cancelled",
    };
    ToolOutput::ok(json!({"status": status}))
}

fn difference(before: &str, after: &str) -> String {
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
    let mut message = format!("@@ {} @@\n", prefix + 1);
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
