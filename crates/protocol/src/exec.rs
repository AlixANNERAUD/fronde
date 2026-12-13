//! In-process contract between the hub and the agent for `exec_in_folder`.

use std::path::PathBuf;
use std::time::Duration;

/// A program to run in an approved folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    /// The approved working directory. The agent checks it is still canonical before launch.
    pub folder: PathBuf,
    /// Whether the command may write in `folder`.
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
