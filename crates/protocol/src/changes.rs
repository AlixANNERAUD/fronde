//! Read-only views of changes in a project's checkout, never sent to the agent.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FileChange {
    // Relative to the checkout, not the working folder.
    pub path: String,
    pub change: ChangeKind,
    // Complete unified hunks without file headers. Empty for an empty file.
    pub patch: String,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct TurnChanges {
    // The entry that prompted this turn, not its position in a list of turns.
    pub seq: u64,
    pub files: Vec<FileChange>,
    // A snapshot or a file could not be shown safely and in full.
    pub partial: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChangeSummary {
    pub seq: u64,
    pub files: usize,
    pub additions: usize,
    pub deletions: usize,
    pub partial: bool,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ChangeHistory {
    pub project: bool,
    // Most recently completed first.
    pub turns: Vec<ChangeSummary>,
}
