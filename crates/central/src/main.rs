use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Parser)]
#[command(
    version,
    about = "The central of Fronde: signs people in and relays their traffic to their nodes"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the central.
    Serve {
        #[arg(long)]
        config: PathBuf,
    },
    /// Add, list and remove the people the central signs in, or reset a password.
    Person {
        #[command(subcommand)]
        action: PersonCommand,
    },
}

#[derive(Subcommand)]
enum PersonCommand {
    /// Add a person and show their new password once.
    Add {
        /// Lowercase letters a-z, digits or '-', starting with a letter.
        name: String,
        #[arg(long)]
        config: PathBuf,
    },
    /// Give a person a new random password and show it once. Their browsers must sign in again.
    Password {
        name: String,
        #[arg(long)]
        config: PathBuf,
    },
    /// Remove a person and their nodes.
    Remove {
        name: String,
        #[arg(long)]
        config: PathBuf,
    },
    /// List the people.
    List {
        #[arg(long)]
        config: PathBuf,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    match run(Cli::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> anyhow::Result<()> {
    fronde_db::hardening::harden()?;
    match command {
        Command::Serve { config } => {
            let config = fronde_central::config::load(&config)?;
            let (address, handle) = fronde_central::start(config).await?;
            tracing::info!("fronde-central listening on http://{address}");
            handle.await?;
            Ok(())
        }
        Command::Person { action } => person(action).await,
    }
}

async fn open(config: &Path) -> anyhow::Result<fronde_central::DatabaseConnection> {
    let config = fronde_central::config::load(config)?;
    fronde_central::open(&config.data.dir).await
}

async fn person(action: PersonCommand) -> anyhow::Result<()> {
    use fronde_central::people;
    match action {
        PersonCommand::Add { name, config } => {
            let db = open(&config).await?;
            let password = people::add(&db, &name).await?;
            println!("Added {name}. Password (shown once): {}", *password);
            println!("{name} can change it on the central's page after signing in.");
        }
        PersonCommand::Password { name, config } => {
            let db = open(&config).await?;
            let password = people::reset(&db, &name).await?;
            println!("New password of {name} (shown once): {}", *password);
        }
        PersonCommand::Remove { name, config } => {
            let db = open(&config).await?;
            if !people::remove(&db, &name).await? {
                anyhow::bail!(
                    "no person is named {name}; list them with `fronde-central person list`"
                );
            }
            println!("Removed {name} and their nodes.");
        }
        PersonCommand::List { config } => {
            let db = open(&config).await?;
            for name in people::list(&db).await? {
                println!("{name}");
            }
        }
    }
    Ok(())
}
