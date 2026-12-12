//! A routine is an approved comparison rule, not a saved conversation, permission or tool call.
//! Only the owner's settings page supplies the two lists. A preview has no execution backend.

use crate::config::Config;
use crate::source::Tool;
use crate::tools::{CallContext, ToolOutput, typed_tool_with_context};
use crate::user::Asking;
use fronde_db::{DatabaseConnection, kv};
use fronde_protocol::text::first_hidden;
use fronde_requests::Caller;
use schemars::JsonSchema;
use sea_orm::ConnectionTrait;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub(crate) const TOOL: &str = "routine_propose";
const SCOPE: &str = "private-routines-v1";

/// A relay authenticates its own users but sends no distinct principal to the chat.
pub fn enabled(config: &Config) -> bool {
    config
        .web
        .as_ref()
        .is_some_and(|web| web.auth.is_none() && web.password.is_some())
        && config.links.is_empty()
        && config.central.is_none()
        && !config.data.user.trim().is_empty()
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Matching {
    Exact,
    IgnoreAsciiCase,
}

#[derive(Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Recipe {
    /// Name the comparison. Reusing the name proposes a new version.
    title: String,
    /// Label of the first list, never the references themselves.
    left: String,
    /// A different label for the second list.
    right: String,
    matching: Matching,
}

// A schema mismatch can quote an unknown field or a rejected enum value. Keep those
// out of the model's error even when the malformed argument contains a held secret.
#[derive(JsonSchema)]
#[schemars(transparent)]
struct Proposal(Recipe);

impl<'de> Deserialize<'de> for Proposal {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        serde_json::from_value(serde_json::Value::deserialize(input)?)
            .map(Self)
            .map_err(|_| serde::de::Error::custom("give only title, left, right and matching"))
    }
}

/// The opaque revision selects one immutable rule within this owner's node database.
#[derive(Deserialize, Serialize)]
pub struct Revision {
    revision: String,
    version: u32,
    #[serde(flatten)]
    recipe: Recipe,
}

pub async fn list(db: &impl ConnectionTrait, owner: &str) -> anyhow::Result<Vec<Revision>> {
    match kv::get(db, SCOPE, owner).await? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(Vec::new()),
    }
}

fn latest<'a>(all: &'a [Revision], title: &str) -> Option<&'a Revision> {
    all.iter().find(|r| r.recipe.title == title)
}

pub(crate) fn tool(db: DatabaseConnection, owner: String, asking: Asking) -> Tool {
    typed_tool_with_context(
        TOOL,
        "Propose a private two-list reference comparison after a successful task. Give labels only (1 to 60 characters), never data or secrets. Wait for the owner's approval. Saves a version for manual previews, never a schedule or write permission.",
        true,
        move |context: CallContext, Proposal(recipe): Proposal| {
            let (db, owner, asking) = (db.clone(), owner.clone(), asking.clone());
            async move {
                // Refuse before even looking up the name. A duplicate reveals a private rule.
                let allowed = match (&context.caller, &asking.threads) {
                    (Caller::Thread(thread), Some(threads)) if context.turn.is_some() => {
                        !threads.is_sub_agent(*thread).await
                            && threads.is_owner_turn(*thread, context.turn).await
                    }
                    _ => false,
                };
                if !allowed {
                    return ToolOutput::error(
                        "Propose the routine in an active chat turn started by the owner.",
                    );
                }
                propose(&db, &owner, &asking, &context, recipe).await.unwrap_or_else(|_| {
                    ToolOutput::error("Cannot read or save the routine. Check Settings and the node's database before retrying.")
                })
            }
        },
    )
}

async fn propose(
    db: &DatabaseConnection,
    owner: &str,
    asking: &Asking,
    context: &CallContext,
    recipe: Recipe,
) -> anyhow::Result<ToolOutput> {
    let labels = [
        recipe.title.as_str(),
        recipe.left.as_str(),
        recipe.right.as_str(),
    ];
    if labels.iter().any(|label| {
        label.is_empty()
            || label.trim() != *label
            || label.chars().count() > 60
            || first_hidden(label, false).is_some()
    }) || recipe.left.eq_ignore_ascii_case(&recipe.right)
        || asking.requests.holds_secret(&context.caller, &labels).await
    {
        return Ok(ToolOutput::error(
            "Use two distinct list labels and a title, each 1 to 60 visible characters without secrets.",
        ));
    }
    let before = list(db, owner).await?;
    let previous = latest(&before, &recipe.title);
    if previous.is_some_and(|old| old.recipe == recipe) {
        return Ok(ToolOutput::error(
            "This version already exists. Open Settings to preview it.",
        ));
    }
    let version = previous.map_or(1, |old| old.version + 1);
    let matching = match recipe.matching {
        Matching::Exact => "Comparaison exacte",
        Matching::IgnoreAsciiCase => "Comparaison sans distinction de casse (A–Z)",
    };
    let message = format!(
        "Enregistrer la routine privée « {} » (v{version}) ?\n\n{matching} des références :\n1. {}\n2. {}\n\nSimulation manuelle dans les réglages. Aucune liste enregistrée, aucun accès ni changement autorisé.",
        recipe.title, recipe.left, recipe.right
    );
    let id = match asking
        .approve_change(context, TOOL, message.clone(), "Enregistrer")
        .await
    {
        Ok(id) => id,
        Err(out) => return Ok(out),
    };
    if !asking.requests.approved_change(id, owner, &message).await?
        || asking.requests.holds_secret(&context.caller, &labels).await
    {
        return Ok(ToolOutput::error(
            "No current owner approval for this exact rule. Propose it again from the chat.",
        ));
    }
    // Never hold the write lock while the owner decides. Concurrent proposals must not
    // silently change which revision the owner saw or overwrite another routine.
    let tx = fronde_db::begin_write(db).await?;
    let mut versions = list(&tx, owner).await?;
    if latest(&versions, &recipe.title).map(|r| &r.revision) != previous.map(|r| &r.revision) {
        return Ok(ToolOutput::error(
            "The routine changed during review. Check Settings and propose again.",
        ));
    }
    versions.insert(
        0,
        Revision {
            revision: Uuid::new_v4().to_string(),
            version,
            recipe,
        },
    );
    kv::set(&tx, SCOPE, owner, serde_json::to_vec(&versions)?, None).await?;
    tx.commit().await?;
    Ok(ToolOutput::ok(
        json!({"status":"saved", "version": version}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    revision: String,
    left: Vec<String>,
    right: Vec<String>,
}

#[derive(Default, Serialize)]
pub struct Report {
    matched: Vec<(usize, usize)>,
    left_only: Vec<usize>,
    right_only: Vec<usize>,
    ambiguous_left: Vec<usize>,
    ambiguous_right: Vec<usize>,
}

impl Inputs {
    pub fn valid(&self) -> bool {
        Uuid::try_parse(&self.revision).is_ok()
            && [&self.left, &self.right].iter().all(|list| {
                (1..=500).contains(&list.len())
                    && list.iter().all(|reference| {
                        (1..=128).contains(&reference.len())
                            && reference.trim() == reference
                            && first_hidden(reference, false).is_none()
                    })
            })
    }

    /// Return one-based line numbers only. A repeated reference on either side is never paired.
    pub fn preview(self, versions: &[Revision]) -> Option<Report> {
        let version = versions.iter().find(|v| v.revision == self.revision)?;
        let mut groups = HashMap::<String, [Vec<usize>; 2]>::new();
        for (side, list) in [self.left, self.right].into_iter().enumerate() {
            for (index, mut reference) in list.into_iter().enumerate() {
                if version.recipe.matching == Matching::IgnoreAsciiCase {
                    reference.make_ascii_lowercase();
                }
                groups.entry(reference).or_default()[side].push(index + 1);
            }
        }
        let mut report = Report::default();
        for [left, right] in groups.into_values() {
            match (left.as_slice(), right.as_slice()) {
                ([a], [b]) => report.matched.push((*a, *b)),
                ([a], []) => report.left_only.push(*a),
                ([], [b]) => report.right_only.push(*b),
                _ => {
                    report.ambiguous_left.extend(left);
                    report.ambiguous_right.extend(right);
                }
            }
        }
        report.matched.sort_unstable();
        report.left_only.sort_unstable();
        report.right_only.sort_unstable();
        report.ambiguous_left.sort_unstable();
        report.ambiguous_right.sort_unstable();
        Some(report)
    }
}

#[cfg(test)]
mod tests;
