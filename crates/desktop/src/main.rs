use fronde_desktop::{Invocation, invocation};
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().collect();
    match invocation(&arguments) {
        Invocation::CommandLine => fronde::cli::run(arguments),
        Invocation::Application { hidden, quit } => fronde_desktop::app::run(hidden, quit),
    }
}
