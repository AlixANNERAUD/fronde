//! The Fronde desktop application: a node in the application's own process, and a window that
//! shows its web interface (ADR 0026).
//!
//! Without the `app` feature the crate is only the decisions that need no window, so that the
//! workspace builds and tests it on a machine without the system's web view.

#[cfg(feature = "app")]
pub mod app;
pub mod autostart;
pub mod navigation;
pub mod notices;
pub mod setup;

use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Starts the application without showing its window: how it starts at login.
pub const HIDDEN: &str = "--hidden";
/// Stops the application that runs, for a desktop that shows no tray icon.
pub const QUIT: &str = "--quit";

/// What the binary was started for.
#[derive(Debug, PartialEq, Eq)]
pub enum Invocation {
    /// The `fronde` command line: the binary also stands for `fronde`, which an agent runs, and
    /// is the helper that confines an agent.
    CommandLine,
    Application {
        hidden: bool,
        quit: bool,
    },
}

/// Reads `arguments`, the program's name first.
pub fn invocation(arguments: &[OsString]) -> Invocation {
    let named_fronde = arguments
        .first()
        .and_then(|program| Path::new(program).file_name())
        .is_some_and(|name| name == "fronde");
    let rest = arguments.get(1..).unwrap_or_default();
    let own = |argument: &OsString| {
        [HIDDEN, QUIT]
            .map(OsStr::new)
            .contains(&argument.as_os_str())
    };
    if named_fronde || !rest.iter().all(own) {
        return Invocation::CommandLine;
    }
    Invocation::Application {
        hidden: rest.iter().any(|argument| argument == HIDDEN),
        quit: rest.iter().any(|argument| argument == QUIT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(arguments: &[&str]) -> Invocation {
        invocation(&arguments.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_application_takes_only_its_own_arguments() {
        let application = |hidden, quit| Invocation::Application { hidden, quit };
        assert_eq!(
            read(&["/usr/bin/fronde-desktop"]),
            application(false, false)
        );
        assert_eq!(
            read(&["fronde-desktop", "--hidden"]),
            application(true, false)
        );
        assert_eq!(
            read(&["fronde-desktop", "--quit"]),
            application(false, true)
        );
    }

    #[test]
    fn everything_else_is_the_command_line() {
        for arguments in [
            // What an agent runs, found on its PATH.
            &["fronde"][..],
            &[
                "/home/a/.local/share/fronde-desktop/bin/fronde",
                "search",
                "x",
            ],
            // The confinement helper, started through the same link.
            &["fronde", "__confine", "--policy", "{}", "--", "agent"],
            &["fronde-desktop", "link", "https://central.example"],
            &["fronde-desktop", "--version"],
            &["fronde-desktop", "--hidden", "search"],
        ] {
            assert_eq!(read(arguments), Invocation::CommandLine, "{arguments:?}");
        }
    }
}
