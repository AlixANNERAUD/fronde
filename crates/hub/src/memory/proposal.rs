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
        url: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MemoryConfig;
    use crate::memory::MemoryStore;
    use crate::memory::index::MemoryIndex;
    use crate::memory::tools::with_proposals;
    use crate::tools::Registry;
    use fronde_protocol::Outcome;
    use fronde_requests::{Journal, Redactor, Requests};
    use sea_orm::EntityTrait;
    use std::sync::Mutex;
    use tokio_util::sync::CancellationToken;

    #[derive(Default)]
    struct Cards(Mutex<Vec<Card>>);

    /// The value that the journal holds.
    const HELD: &str = "canary-held";

    #[async_trait::async_trait]
    impl Journal for Cards {
        async fn redactor(&self, _: &Caller) -> Redactor {
            Box::new(|text: &str| text.replace(HELD, "<secret>"))
        }

        async fn announce(&self, _: &str, _: u64, card: &Card, _: &Caller) -> anyhow::Result<u64> {
            self.0.lock().unwrap().push(card.clone());
            Ok(1)
        }

        async fn close(&self, _: &str, _: u64, _: &Outcome, _: Option<&str>) -> anyhow::Result<()> {
            Ok(())
        }
    }

    async fn setup() -> (tempfile::TempDir, Registry, Arc<Cards>) {
        let dir = tempfile::tempdir().unwrap();
        let cfg = MemoryConfig {
            memory_limit: 4000,
            user_limit: 2000,
            git: false,
        };
        let store = Arc::new(
            MemoryStore::open(&dir.path().join("memory"), &cfg, chrono_tz::Europe::Paris).unwrap(),
        );
        let db = fronde_db::open(dir.path()).await.unwrap();
        let index = Arc::new(MemoryIndex::new(db.clone()));
        let cards = Arc::new(Cards::default());
        let requests = Requests::open(db, cards.clone()).await.unwrap();
        let asking = Asking {
            requests,
            threads: None,
        };
        let registry = Registry::new();
        for (def, handler) in with_proposals(
            store,
            index,
            false,
            Some((asking, dir.path().join("skills"))),
        ) {
            registry.register(def, handler).unwrap();
        }
        (dir, registry, cards)
    }

    fn outside() -> CallContext {
        CallContext {
            caller: Caller::Mcp("test".into()),
            topic: "conversation".into(),
            turn: None,
            cancelled: CancellationToken::new(),
        }
    }

    #[tokio::test]
    async fn crlf_is_normalised_before_difference() {
        let (dir, registry, cards) = setup().await;
        std::fs::write(
            dir.path().join("memory/MEMORY.md"),
            "- First line\r\n- Second line\r\n",
        )
        .unwrap();
        let context = outside();
        context.cancelled.cancel();
        let output = registry
            .call_as(
                &context,
                "memory_propose",
                json!({"file": "memory", "text": "Third line"}),
            )
            .await;
        assert!(!output.is_error, "{}", output.to_text());

        let skills = dir.path().join("skills");
        std::fs::create_dir_all(skills.join("review")).unwrap();
        std::fs::write(skills.join("review/SKILL.md"), "# Review\r\nStep 1\r\n").unwrap();
        let unchanged = registry
            .call_as(
                &context,
                "skill_propose",
                json!({"name": "review", "content": "# Review\nStep 1\n"}),
            )
            .await;
        assert!(unchanged.is_error);
        assert!(unchanged.to_text().contains("makes no change"));

        let changed = registry
            .call_as(
                &context,
                "skill_propose",
                json!({"name": "review", "content": "# Review\nStep 1\nStep 2\n"}),
            )
            .await;
        assert!(!changed.is_error, "{}", changed.to_text());

        let recorded = cards.0.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        let Card::Form {
            body: Some(mem_diff),
            ..
        } = &recorded[0]
        else {
            panic!()
        };
        assert_eq!(mem_diff, "@@ 3 @@\n+- Third line\n");
        let Card::Form {
            body: Some(skill_diff),
            ..
        } = &recorded[1]
        else {
            panic!()
        };
        assert_eq!(skill_diff, "@@ 3 @@\n+Step 2\n");
    }

    #[tokio::test]
    async fn a_proposal_with_a_held_value_is_refused_and_not_stored() {
        let (dir, registry, cards) = setup().await;
        std::fs::write(
            dir.path().join("memory/MEMORY.md"),
            format!("- Code {HELD}\n"),
        )
        .unwrap();
        // In the new text, and in the file that the change keeps for the review.
        for (tool, arguments) in [
            (
                "memory_propose",
                json!({"file": "memory", "text": format!("Le code est {HELD}")}),
            ),
            (
                "memory_propose",
                json!({"file": "memory", "old": "Code", "text": "Rien"}),
            ),
            (
                "skill_propose",
                json!({"name": "review", "content": format!("# Review\n{HELD}\n")}),
            ),
        ] {
            let output = registry.call_as(&outside(), tool, arguments).await;
            assert!(output.is_error, "{tool}: {}", output.to_text());
            let text = output.to_text();
            assert!(text.contains("holds a secret"), "{tool}: {text}");
            assert!(!text.contains("canary"), "{tool}: {text}");
        }
        assert!(cards.0.lock().unwrap().is_empty(), "no card");
        let db = fronde_db::open(dir.path()).await.unwrap();
        let stored = fronde_entity::requests::Entity::find()
            .all(&db)
            .await
            .unwrap();
        assert!(stored.is_empty(), "{stored:?}");
    }

    #[tokio::test]
    async fn oversize_difference_is_refused() {
        let (_dir, registry, _) = setup().await;
        let output = registry
            .call_as(
                &outside(),
                "skill_propose",
                json!({"name": "huge", "content": "x".repeat(33 * 1024)}),
            )
            .await;
        assert!(output.is_error);
        assert!(
            output
                .to_text()
                .contains("The complete change cannot fit on a card"),
            "{}",
            output.to_text()
        );
    }
}
