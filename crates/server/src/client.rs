use anyhow::{Context as _, Result, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use clap::{Args, Subcommand, ValueEnum};
use fronde_hub::mcp::COMMAND_LINE_CLIENT;
use fronde_hub::origin::Origin;
use fronde_hub::threads::AccountStatus;
use fronde_protocol::request::MAX_LABEL;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation, Tool,
};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt as _};
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::io::{self, Read as _, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const FREE_TEXT_CHOICES: [&str; 2] = ["Answer in my own words", "No answer"];

#[derive(Args, Clone)]
pub struct Connection {
    /// Base URL of the hub. Overrides FRONDE_URL.
    #[arg(long)]
    url: Option<String>,
}

#[derive(Args, Clone)]
pub struct CallOptions {
    #[command(flatten)]
    connection: Connection,
    /// Maximum wait for the hub call, in seconds.
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u32).range(1..))]
    timeout: u32,
}

#[derive(Subcommand)]
pub enum Command {
    /// Find tools and service operations that match a need.
    Search {
        #[command(flatten)]
        options: CallOptions,
        need: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=10))]
        limit: Option<u8>,
        /// Print the matches as JSON.
        #[arg(long)]
        json: bool,
    },
    /// List tools by the part of their name before the first underscore.
    Ls {
        #[command(flatten)]
        options: CallOptions,
        prefix: Option<String>,
        /// Print a JSON array of tools.
        #[arg(long)]
        json: bool,
    },
    /// Show the inputs for a tool or service operation.
    Describe {
        #[command(flatten)]
        options: CallOptions,
        tool: String,
        /// Print the tool and its input schema as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Call a tool with a JSON object as arguments.
    Run {
        #[command(flatten)]
        options: CallOptions,
        tool: String,
        /// Arguments as a JSON object. Use '-' to read from standard input.
        #[arg(long)]
        json: Option<String>,
        /// Print the result as JSON, including when it is a string.
        #[arg(long)]
        json_output: bool,
    },
    /// Show subscription usage and live agent counts.
    Accounts {
        #[command(flatten)]
        options: CallOptions,
        /// Print the accounts as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Ask one question in the chat and wait for the answer.
    Ask {
        #[command(flatten)]
        connection: Connection,
        question: String,
        /// Supply two to four choices. The person can also type an answer.
        #[arg(long = "choice")]
        choices: Vec<String>,
        /// Print the answer and its status as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Export a service's writes as JSON Lines.
    Journal {
        #[command(flatten)]
        options: CallOptions,
        service: String,
        /// Include writes at or after this RFC 3339 timestamp.
        #[arg(long)]
        since: Option<String>,
    },
    /// Approve a batch of writes from this thread.
    Lease {
        #[command(flatten)]
        connection: Connection,
        service: String,
        /// Read the plan shown on the approval card from this file.
        #[arg(long)]
        plan: PathBuf,
        /// Maximum number of writes during the lease.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        max: u32,
    },
    /// Read data from the paired browser.
    Browser {
        #[command(subcommand)]
        action: BrowserCommand,
    },
    #[command(skip)]
    Service(ServiceCommand),
    /// Propose changes to the shared skills.
    Skill {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        action: SkillCommand,
    },
    /// Propose changes to memory.
    Memory {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        action: MemoryCommand,
    },
    /// Manage recurring tasks.
    Schedule {
        #[command(flatten)]
        connection: Connection,
        #[command(subcommand)]
        action: ScheduleCommand,
    },
    /// Print the bundled Python module.
    PythonModule,
    /// Run a program in a folder outside the thread's folders, once the owner approves it.
    ///
    /// The program is confined to the folder and the thread's working folder. Its output goes to
    /// this command's, and its exit status is this command's: 124 when it ran out of time,
    /// 128 plus the signal number when a signal killed it.
    Exec {
        #[command(flatten)]
        connection: Connection,
        /// The folder to run in.
        #[arg(long = "in", value_name = "FOLDER")]
        folder: PathBuf,
        /// Let the program create, change and delete files in the folder.
        #[arg(long)]
        write: bool,
        /// Kill the program after this many seconds.
        #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u32).range(1..=3600))]
        timeout: u32,
        /// The program and its arguments, after `--`.
        #[arg(last = true, required = true, value_name = "PROGRAM")]
        command: Vec<String>,
    },
}

#[derive(Clone, Subcommand)]
pub enum ServiceCommand {
    /// List services and their origins.
    Ls {
        #[command(flatten)]
        options: CallOptions,
    },
    /// Open a setup card for a service origin.
    Add {
        #[command(flatten)]
        connection: Connection,
        name: String,
        #[arg(long)]
        origin: String,
        /// How to collect the credential on the card.
        #[arg(long, value_enum)]
        credential: Option<Credential>,
        /// Header for an API token. Defaults to Authorization with the Bearer scheme.
        #[arg(long)]
        header: Option<String>,
        /// Write policy. A new service defaults to lease.
        #[arg(long, value_enum)]
        policy: Option<Policy>,
        /// Use the read-only policy for a bank unless an explicit policy is supplied.
        #[arg(long)]
        bank: bool,
        /// Lifetime that the card offers first: hours or days, such as 12h or 30d.
        #[arg(long, value_name = "<n>h|<n>d")]
        expires: Option<String>,
    },
    /// Remove a service and its credentials.
    Remove {
        #[command(flatten)]
        connection: Connection,
        name: String,
        /// Remove directly from this node's database while the node is stopped.
        #[arg(long, conflicts_with = "url")]
        config: Option<PathBuf>,
    },
    /// Ask the owner to sign in to a service in the paired browser.
    Connect(BrowserConnect),
    /// Import cookies for use when the paired browser is closed.
    ExportCookies {
        #[command(flatten)]
        connection: Connection,
        service: String,
        /// Paired device identifier, required if several devices are connected.
        #[arg(long)]
        device: Option<String>,
        /// Lifetime that the card offers first: hours or days, such as 12h or 30d.
        #[arg(long, value_name = "<n>h|<n>d")]
        expires: Option<String>,
    },
    /// Index a published API schema for a service origin.
    Schema {
        #[command(flatten)]
        options: CallOptions,
        service: String,
        authority: String,
        document: PathBuf,
        /// OpenAPI base path or GraphQL endpoint path.
        #[arg(long)]
        path: Option<String>,
    },
}

#[derive(Clone, Args)]
pub struct BrowserConnect {
    #[command(flatten)]
    connection: Connection,
    service: String,
    /// Sign-in page.
    #[arg(long)]
    start: String,
    /// Use the read-only policy.
    #[arg(long)]
    bank: bool,
    /// Paired device identifier, required if several devices are connected.
    #[arg(long)]
    device: Option<String>,
}

#[derive(Subcommand)]
pub enum BrowserCommand {
    /// Read the network record for the tabs that Fronde owns.
    Requests {
        #[command(flatten)]
        options: CallOptions,
        #[arg(long)]
        tab: Option<u64>,
        #[arg(long)]
        after: Option<u64>,
        #[arg(long)]
        limit: Option<u32>,
        /// Paired device identifier, required if several devices are connected.
        #[arg(long)]
        device: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Credential {
    Token,
    Curl,
    None,
}

#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    #[value(name = "read_only", alias = "read-only")]
    ReadOnly,
    Lease,
    Allow,
}

#[derive(Subcommand)]
pub enum SkillCommand {
    /// Propose a new or revised skill.
    Propose(SkillProposal),
}

#[derive(Subcommand)]
pub enum MemoryCommand {
    /// Propose a memory change.
    Propose(MemoryProposal),
}

#[derive(Args)]
pub struct SkillProposal {
    /// Local directory containing SKILL.md. Its name becomes the skill name.
    directory: PathBuf,
}

impl SkillProposal {
    fn arguments(&self) -> Result<Map<String, Value>> {
        let directory = self.directory.canonicalize().with_context(|| {
            format!(
                "cannot open the skill directory {}",
                self.directory.display()
            )
        })?;
        let name = directory
            .file_name()
            .and_then(|name| name.to_str())
            .context("pass a named skill directory with a UTF-8 name")?;
        for entry in std::fs::read_dir(&directory)? {
            let entry = entry?;
            anyhow::ensure!(
                entry.file_name() == "SKILL.md",
                "The skill directory contains {}. Put the content in SKILL.md, or add the file by hand to the shared skills repository and commit it.",
                entry.path().display()
            );
        }
        let path = directory.join("SKILL.md");
        let content = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "cannot read {}. Pass a directory with a UTF-8 SKILL.md",
                path.display()
            )
        })?;
        object(json!({"name": name, "content": content}))
    }
}

#[derive(Args)]
pub struct MemoryProposal {
    #[arg(value_parser = ["user", "memory", "journal"])]
    file: String,
    /// Text to add or the replacement text. Use an empty string to remove a line.
    text: String,
    /// Exact text to replace. Omit to add a line.
    #[arg(long)]
    old: Option<String>,
}

impl MemoryProposal {
    fn arguments(&self) -> Result<Map<String, Value>> {
        object(match &self.old {
            Some(old) => json!({"file": self.file, "old": old, "text": self.text}),
            None => json!({"file": self.file, "text": self.text}),
        })
    }
}

#[derive(Subcommand)]
pub enum ScheduleCommand {
    /// Ask the owner to approve a recurring task. Waits up to 10 minutes.
    Propose {
        #[arg(long)]
        title: String,
        /// Five fields: minute, hour, day of month, month, day of week.
        #[arg(long, allow_hyphen_values = true)]
        rule: String,
        #[arg(long)]
        task: String,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        account: Option<String>,
    },
    /// List recurring tasks.
    Ls,
    /// Ask the owner to approve removal of a recurring task. Waits up to 10 minutes.
    Remove { id: i64 },
}

impl ScheduleCommand {
    fn call(&self) -> (&'static str, Value) {
        match self {
            Self::Propose {
                title,
                rule,
                task,
                provider,
                account,
            } => (
                "schedules_propose",
                json!({"title": title, "rule": rule, "task": task, "provider": provider, "account": account}),
            ),
            Self::Ls => ("schedules_list", json!({})),
            Self::Remove { id } => ("schedules_remove", json!({"id": id})),
        }
    }
}

type Client = RunningService<RoleClient, ClientConfig>;

impl Command {
    pub async fn run(&self) -> Result<ExitCode> {
        if let Self::Exec {
            connection,
            folder,
            write,
            timeout,
            command,
        } = self
        {
            return exec(connection, folder, *write, *timeout, command).await;
        }
        self.run_client()
            .await
            .map(|()| ExitCode::SUCCESS)
            .or_else(|error| {
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
                    || error
                        .downcast_ref::<serde_json::Error>()
                        .is_some_and(|error| {
                            error.io_error_kind() == Some(io::ErrorKind::BrokenPipe)
                        })
                {
                    Ok(ExitCode::SUCCESS)
                } else {
                    Err(error)
                }
            })
    }

    async fn run_client(&self) -> Result<()> {
        let (connection, timeout) = match self {
            Self::Search { options, .. }
            | Self::Ls { options, .. }
            | Self::Describe { options, .. }
            | Self::Accounts { options, .. }
            | Self::Run { options, .. }
            | Self::Journal { options, .. }
            | Self::Browser {
                action: BrowserCommand::Requests { options, .. },
            }
            | Self::Service(
                ServiceCommand::Ls { options } | ServiceCommand::Schema { options, .. },
            ) => (&options.connection, Some(options.timeout)),
            Self::Ask { connection, .. }
            | Self::Lease { connection, .. }
            | Self::Skill { connection, .. }
            | Self::Memory { connection, .. }
            | Self::Schedule { connection, .. }
            | Self::Service(
                ServiceCommand::Add { connection, .. }
                | ServiceCommand::Remove { connection, .. }
                | ServiceCommand::Connect(BrowserConnect { connection, .. })
                | ServiceCommand::ExportCookies { connection, .. },
            ) => (connection, None),
            Self::Exec { .. } => unreachable!("run returns before connecting here"),
            Self::PythonModule => {
                let mut output = io::stdout();
                output.write_all(crate::PYTHON_MODULE)?;
                output.flush()?;
                return Ok(());
            }
        };
        let call = match self {
            Self::Run { tool, json, .. } => Some((tool.as_str(), arguments(json.as_deref())?)),
            Self::Ask {
                question, choices, ..
            } => Some(("user_ask", question_arguments(question, choices)?)),
            Self::Lease {
                service, plan, max, ..
            } => {
                let plan = std::fs::read_to_string(plan)
                    .with_context(|| format!("Cannot read the plan file {}", plan.display()))?;
                Some((
                    "services_lease",
                    object(json!({"service": service, "plan": plan, "max": max}))?,
                ))
            }
            Self::Service(ServiceCommand::Add {
                name,
                origin,
                credential,
                header,
                policy,
                bank,
                expires,
                ..
            }) => {
                let credential = credential.unwrap_or(Credential::Token);
                check_expires(expires.as_deref())?;
                Some((
                    "services_add",
                    object(json!({
                        "name": name, "origin": origin, "credential": credential,
                        "header": header, "policy": policy, "bank": bank, "expires": expires
                    }))?,
                ))
            }
            Self::Service(ServiceCommand::Remove { name, .. }) => {
                Some(("services_remove", object(json!({"name": name}))?))
            }
            Self::Service(ServiceCommand::Connect(BrowserConnect {
                service,
                start,
                bank,
                device,
                ..
            })) => Some((
                "services_connect",
                object(
                    json!({"service": service, "start": start, "bank": bank, "device": device}),
                )?,
            )),
            Self::Service(ServiceCommand::ExportCookies {
                service,
                device,
                expires,
                ..
            }) => {
                check_expires(expires.as_deref())?;
                Some((
                    "services_export_cookies",
                    object(json!({"service": service, "device": device, "expires": expires}))?,
                ))
            }
            Self::Browser {
                action:
                    BrowserCommand::Requests {
                        tab,
                        after,
                        limit,
                        device,
                        ..
                    },
            } => Some((
                "browser_requests",
                object(json!({"tab": tab, "after": after, "limit": limit, "device": device}))?,
            )),
            Self::Service(ServiceCommand::Schema {
                service,
                authority,
                document,
                path,
                ..
            }) => {
                let mut bytes = Vec::new();
                std::fs::File::open(document)
                    .with_context(|| format!("Cannot open the schema {}", document.display()))?
                    .take(fronde_hub::services::SCHEMA_LIMIT as u64 + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= fronde_hub::services::SCHEMA_LIMIT,
                    "Use a JSON schema up to 1 MiB."
                );
                let document: Value = serde_json::from_slice(&bytes).context(
                    "Use an OpenAPI 3 document or a GraphQL introspection result in JSON.",
                )?;
                Some((
                    "services_schema",
                    object(json!({
                        "service": service, "authority": authority, "document": document, "path": path
                    }))?,
                ))
            }
            Self::Skill {
                action: SkillCommand::Propose(proposal),
                ..
            } => Some(("skill_propose", proposal.arguments()?)),
            Self::Memory {
                action: MemoryCommand::Propose(proposal),
                ..
            } => Some(("memory_propose", proposal.arguments()?)),
            Self::Schedule { action, .. } => {
                let (tool, arguments) = action.call();
                Some((tool, object(arguments)?))
            }
            _ => None,
        };
        let mut client = connect(connection.url.as_deref()).await?;
        let mut output = io::stdout();
        let execute = self.execute(&client, call, &mut output);
        let result = match timeout {
            Some(seconds) => tokio::time::timeout(Duration::from_secs(seconds.into()), execute)
                .await
                .with_context(|| format!("hub call exceeded --timeout of {seconds} s"))
                .and_then(|result| result),
            None => execute.await,
        };
        let _ = client.close_with_timeout(Duration::from_secs(2)).await;
        output.flush()?;
        if let Some(next) = result? {
            writeln!(io::stderr(), "next: {next}")?;
        }
        Ok(())
    }

    async fn execute(
        &self,
        client: &Client,
        call: Option<(&str, Map<String, Value>)>,
        out: &mut impl Write,
    ) -> Result<Option<String>> {
        let next = match self {
            Self::Search {
                need, limit, json, ..
            } => {
                let arguments = json!({"need": need, "limit": limit});
                let (result, next) = call_tool(client, "search_tools", object(arguments)?).await?;
                if *json {
                    write_json(out, &result)?;
                    return Ok(next);
                }
                let matches = result
                    .as_array()
                    .context("expected a list from search_tools")?;
                for item in matches {
                    let name = item["name"]
                        .as_str()
                        .or_else(|| item["integration"].as_str())
                        .or_else(|| item["service"].as_str())
                        .or_else(|| item["operation"].as_str());
                    if let Some(name) = name {
                        let description = item["description"].as_str().unwrap_or_default();
                        let description =
                            description.split_whitespace().collect::<Vec<_>>().join(" ");
                        let status = item["status"]
                            .as_str()
                            .map(|status| format!(" ({status})"))
                            .unwrap_or_default();
                        writeln!(out, "{name}{status}\t{description}")?;
                    }
                }
                next
            }
            Self::Ls { prefix, json, .. } => {
                let mut tools = client.list_all_tools().await.context("cannot list tools")?;
                let prefix = prefix.as_deref().map(|prefix| prefix.trim_end_matches('/'));
                let services = if prefix.is_none_or(|prefix| prefix == "services")
                    && tools.iter().any(|tool| tool.name == "services_list")
                {
                    let (services, _) = call_tool(client, "services_list", Map::new()).await?;
                    service_entries(services)?
                } else {
                    Vec::new()
                };
                tools.retain(|tool| prefix.is_none_or(|prefix| group(&tool.name) == prefix));
                tools.sort_by(|first, second| first.name.cmp(&second.name));
                if *json {
                    let mut entries = tools
                        .iter()
                        .map(serde_json::to_value)
                        .collect::<Result<Vec<_>, _>>()?;
                    entries.extend(services);
                    write_json(out, &entries)?;
                } else {
                    write_tree(out, &tools)?;
                    write_services(out, &services)?;
                }
                None
            }
            Self::Describe { tool, json, .. } if tool.starts_with("services/") => {
                let (operation, next) = call_tool(
                    client,
                    "services_describe",
                    object(serde_json::json!({"name": tool}))?,
                )
                .await?;
                if !*json {
                    let method = operation["method"].as_str().unwrap_or_default();
                    let path = operation["gateway_path"].as_str().unwrap_or_default();
                    let description = operation["description"].as_str().unwrap_or_default();
                    writeln!(out, "{method} {path}\n{description}")?;
                    write_json(out, &operation["details"])?;
                } else {
                    write_json(out, &operation)?;
                }
                next
            }
            Self::Describe { tool, json, .. } => {
                let definition = client
                    .list_all_tools()
                    .await
                    .context("cannot list tools")?
                    .into_iter()
                    .find(|definition| definition.name == tool.as_str())
                    .with_context(|| unknown_tool(tool))?;
                if *json {
                    write_json(out, &definition)?;
                } else {
                    write_description(out, &definition)?;
                }
                None
            }
            Self::Accounts { json, .. } => {
                let (result, next) = call_tool(client, "accounts_list", Map::new()).await?;
                if *json {
                    write_json(out, &result)?;
                } else {
                    let accounts: Vec<AccountStatus> = serde_json::from_value(result)
                        .context("expected a list of accounts from accounts_list")?;
                    for account in accounts {
                        write_account(out, account)?;
                    }
                }
                next
            }
            Self::Run { json_output, .. }
            | Self::Ask {
                json: json_output, ..
            } => {
                let (name, arguments) = call.expect("tool call prepared before connecting");
                let file_tool = match (name, arguments.get("name").and_then(Value::as_str)) {
                    ("browser_screenshot", _) | ("use_tool", Some("browser_screenshot")) => {
                        Some("browser_screenshot")
                    }
                    ("browser_download", _) | ("use_tool", Some("browser_download")) => {
                        Some("browser_download")
                    }
                    _ => None,
                };
                let (mut result, mut next) = call_tool(client, name, arguments).await?;
                if let Some(file_tool) = file_tool {
                    let directory = std::env::current_dir()
                        .context("Open a writable directory before saving a browser file.")?;
                    let path = save_browser_file(file_tool, &mut result, &directory)?;
                    if result["truncated"] == true {
                        next = Some(
                            "The download exceeded 8 MiB. The file contains the first 8 MiB."
                                .into(),
                        );
                    }
                    if !json_output {
                        writeln!(out, "{path}")?;
                        if file_tool == "browser_download" {
                            let mime = result["mime"].as_str().unwrap_or_default();
                            let filename = result["filename"].as_str().unwrap_or_default();
                            writeln!(out, "MIME type {mime:?}")?;
                            writeln!(out, "Site file name {filename:?}")?;
                        }
                        return Ok(next);
                    }
                }
                let result = match self {
                    Self::Ask { choices, .. } if choices.is_empty() && no_answer(&result) => {
                        json!({"status": "no_answer"})
                    }
                    _ => result,
                };
                if *json_output {
                    write_json(out, &result)?;
                } else if matches!(self, Self::Ask { .. }) {
                    write_answer(out, &result)?;
                } else if let Value::String(text) = result {
                    writeln!(out, "{text}")?;
                } else {
                    write_json(out, &result)?;
                }
                next
            }
            Self::Journal { service, since, .. } => {
                let mut after = None;
                loop {
                    let arguments =
                        object(json!({"service": service, "since": since, "after": after}))?;
                    let (result, _) = call_tool(client, "services_journal", arguments).await?;
                    for entry in result["entries"]
                        .as_array()
                        .context("Expected journal entries.")?
                    {
                        write_json(out, entry)?;
                    }
                    after = result["after"].as_i64();
                    if after.is_none() {
                        break;
                    }
                }
                None
            }
            Self::Service(ServiceCommand::Ls { .. }) => {
                let (services, next) = call_tool(client, "services_list", Map::new()).await?;
                write_services(out, &service_entries(services)?)?;
                next
            }
            Self::Lease { .. }
            | Self::Service(_)
            | Self::Browser { .. }
            | Self::Skill { .. }
            | Self::Memory { .. }
            | Self::Schedule { .. } => {
                let (name, arguments) = call.expect("tool call prepared before connecting");
                let (result, next) = call_tool(client, name, arguments).await?;
                write_json(out, &result)?;
                next
            }
            Self::PythonModule | Self::Exec { .. } => {
                unreachable!("handled before connecting to MCP")
            }
        };
        Ok(next)
    }
}

/// `fronde exec`: asks the hub to run the program, and gives back its output and status. An
/// interrupt or a termination cancels the call, which kills the program.
async fn exec(
    connection: &Connection,
    folder: &Path,
    write: bool,
    timeout: u32,
    command: &[String],
) -> Result<ExitCode> {
    let (program, args) = command.split_first().context("give a program after --")?;
    // The node resolves links; only the current directory is this process's.
    let folder = std::path::absolute(folder)
        .with_context(|| format!("cannot find the folder {}", folder.display()))?;
    let folder = folder.to_str().context("the folder's path must be UTF-8")?;
    let arguments = object(json!({
        "folder": folder,
        "program": program,
        "args": args,
        "write": write,
        "timeout_ms": u64::from(timeout) * 1000,
    }))?;
    let mut client = connect(connection.url.as_deref()).await?;
    let result = tokio::select! {
        result = call_tool(&client, "exec_in_folder", arguments) => result,
        () = interrupted() => Err(anyhow::anyhow!("interrupted: the command is cancelled")),
    };
    let _ = client.close_with_timeout(Duration::from_secs(2)).await;
    let (result, next) = result?;
    io::stdout().write_all(result["stdout"].as_str().unwrap_or_default().as_bytes())?;
    io::stdout().flush()?;
    io::stderr().write_all(result["stderr"].as_str().unwrap_or_default().as_bytes())?;
    if let Some(next) = next {
        writeln!(io::stderr(), "next: {next}")?;
    }
    Ok(ExitCode::from(exit_status(&result)))
}

/// The exit status `fronde exec` ends with for the tool's `result`, as a shell reports one.
fn exit_status(result: &Value) -> u8 {
    let byte = |value: i64| u8::try_from(value).unwrap_or(u8::MAX);
    if let Some(code) = result["exit_code"].as_i64() {
        byte(code)
    } else if let Some(signal) = result["signal"].as_i64() {
        byte(signal.saturating_add(128))
    } else if result["timed_out"] == true {
        124
    } else {
        125
    }
}

/// Returns when this process is told to stop.
async fn interrupted() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Refuses a bad `--expires` before the call, in the same words as `fronde secret set`.
fn check_expires(expires: Option<&str>) -> Result<()> {
    if let Some(expires) = expires {
        fronde_db::secret_store::parse_expiry(expires)?;
    }
    Ok(())
}

fn service_entries(value: Value) -> Result<Vec<Value>> {
    let Value::Array(entries) = value else {
        bail!("Expected a list from services_list.");
    };
    Ok(entries
        .into_iter()
        .map(|mut entry| {
            if let Some(fields) = entry.as_object_mut()
                && let Some(name) = fields.remove("name")
            {
                fields.insert("service".to_owned(), name);
            }
            entry
        })
        .collect())
}

fn write_services(out: &mut impl Write, services: &[Value]) -> io::Result<()> {
    for entry in services {
        if let Some(name) = entry["service"].as_str() {
            let description = entry["description"].as_str().unwrap_or_default();
            writeln!(out, "services/{name}\t{description}")?;
        }
    }
    Ok(())
}

fn write_account(out: &mut impl Write, account: AccountStatus) -> io::Result<()> {
    let default = if account.default { ", default" } else { "" };
    write!(out, "{} ({}{default})", account.name, account.provider)?;
    for window in account.windows {
        let used = window
            .used
            .map_or_else(|| "unknown".to_owned(), |used| format!("{used}%"));
        write!(out, ", {} {used}", window.kind)?;
        if let Some(at) = window.resets_at {
            write!(
                out,
                " (resets {})",
                at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            )?;
        }
    }
    writeln!(
        out,
        ", background {}, {} running, {} idle, {} queued",
        account.background, account.running, account.idle, account.queued,
    )
}

fn connection(
    override_url: Option<&str>,
    path: &[&str],
) -> Result<(reqwest::Client, reqwest::Url, SecretString)> {
    let token = std::env::var("FRONDE_HUB_TOKEN")
        .ok()
        .filter(|token| !token.trim().is_empty())
        .context("set FRONDE_HUB_TOKEN to the hub bearer token")?;
    let token = SecretString::from(token);
    let base = override_url
        .map(str::to_owned)
        .or_else(|| std::env::var("FRONDE_URL").ok())
        .context("set FRONDE_URL to the hub base URL or pass --url")?;
    let mut url = reqwest::Url::parse(&base)
        .context("set FRONDE_URL or --url to an HTTP or HTTPS base URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "set FRONDE_URL or --url to an HTTP or HTTPS base URL without credentials, a query or a fragment"
    );
    let origin = Origin::of_url(&url)?;
    ensure!(
        origin.carries_credentials(),
        "use https:// for a remote hub"
    );
    url.path_segments_mut()
        .expect("HTTP URLs have path segments")
        .pop_if_empty()
        .extend(path);
    let mut http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    if !origin.is_https() {
        // Keep cleartext requests on loopback even with a proxy or a custom resolver.
        http = http.no_proxy();
        if let Some(domain) = origin.domain() {
            let port = origin.port();
            http = http.resolve_to_addrs(
                domain,
                &[
                    SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
                    SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
                ],
            );
        }
    }
    Ok((http.build()?, url, token))
}

async fn connect(override_url: Option<&str>) -> Result<Client> {
    let (http, url, token) = connection(override_url, &["mcp"])?;
    let transport = StreamableHttpClientTransport::with_client(
        http,
        StreamableHttpClientTransportConfig::with_uri(url.as_str())
            .auth_header(token.expose_secret()),
    );
    let info = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new(COMMAND_LINE_CLIENT, env!("CARGO_PKG_VERSION")),
    );
    let hint = || {
        format!(
            "cannot connect to the hub at {url}. Check the URL and FRONDE_HUB_TOKEN, and confirm the hub is running"
        )
    };
    tokio::time::timeout(Duration::from_secs(10), info.serve(transport))
        .await
        .with_context(hint)?
        .with_context(hint)
}

fn arguments(input: Option<&str>) -> Result<Map<String, Value>> {
    let mut from_stdin = String::new();
    let input = match input {
        Some("-") => {
            io::stdin()
                .read_to_string(&mut from_stdin)
                .context("cannot read JSON arguments from standard input")?;
            &from_stdin
        }
        Some(input) => input,
        None => "{}",
    };
    object(
        serde_json::from_str(input)
            .context("pass a valid JSON object with --json or on standard input with --json -")?,
    )
}

fn object(value: Value) -> Result<Map<String, Value>> {
    match value {
        Value::Object(object) => Ok(object),
        _ => bail!("arguments must be a JSON object. Pass an object with --json or use --json -"),
    }
}

fn question_arguments(question: &str, choices: &[String]) -> Result<Map<String, Value>> {
    let labels: Vec<&str> = match choices {
        [] => FREE_TEXT_CHOICES.to_vec(),
        [_, _, ..] if choices.len() <= 4 => {
            let mut labels = HashSet::new();
            for choice in choices {
                let label = choice.trim();
                ensure!(
                    (1..=MAX_LABEL).contains(&label.chars().count()),
                    "each --choice must have 1 to {MAX_LABEL} characters after trimming spaces"
                );
                ensure!(
                    labels.insert(label),
                    "give a different label for each --choice"
                );
            }
            choices.iter().map(|choice| choice.trim()).collect()
        }
        _ => bail!("give two to four --choice options, or omit --choice for a free-text answer"),
    };
    let options: Vec<_> = labels
        .into_iter()
        .map(|label| json!({"label": label, "description": ""}))
        .collect();
    Ok(Map::from_iter([(
        "questions".into(),
        json!([{
            "question": question,
            "header": "Question",
            "options": options,
        }]),
    )]))
}

fn unknown_tool(name: &str) -> String {
    format!("unknown tool {name:?}. Run `fronde search \"<need>\"` to find a tool")
}

async fn call_tool(
    client: &Client,
    name: &str,
    arguments: Map<String, Value>,
) -> Result<(Value, Option<String>)> {
    let result = client
        .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(arguments))
        .await
        .with_context(|| format!("cannot call {name:?}"))?;
    tool_result(name, result)
}

fn tool_result(name: &str, result: CallToolResult) -> Result<(Value, Option<String>)> {
    let text = result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|text| text.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    // The hub sends an envelope in the MCP text block.
    let mut value = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| Value::String(text));
    if result.is_error == Some(true) {
        let error = value.get("error").unwrap_or(&value);
        if let Some(message) = error.as_str() {
            if message.starts_with("unknown tool ") {
                bail!("{}", unknown_tool(name));
            }
            if message.is_empty() {
                bail!("tool returned an error");
            }
            bail!("{message}");
        }
        bail!("{error}");
    }
    let next = value.get("next").and_then(Value::as_str).map(str::to_owned);
    let value = result
        .structured_content
        .or_else(|| value.as_object_mut()?.remove("result"))
        .unwrap_or(value);
    Ok((value, next))
}

fn save_browser_file(name: &str, result: &mut Value, directory: &Path) -> Result<String> {
    let fields = result
        .as_object_mut()
        .context("Expected a browser file result.")?;
    let Some(Value::String(body)) = fields.remove("body") else {
        bail!("The browser returned no file data. Check the browser and node versions.");
    };
    let bytes = STANDARD
        .decode(body)
        .context("The browser returned invalid file data.")?;
    let mut random = [0; 8];
    getrandom::fill(&mut random)
        .map_err(|_| anyhow::anyhow!("Cannot generate a browser file name."))?;
    let identifier = u64::from_ne_bytes(random);
    let name = match name {
        "browser_screenshot" => format!("fronde-screenshot-{identifier:016x}.png"),
        _ => {
            let mime = fields
                .get("mime")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let media_type = mime.split(';').next().unwrap_or_default().trim();
            let extension = match media_type.to_ascii_lowercase().as_str() {
                "application/pdf" => ".pdf",
                "image/png" => ".png",
                "image/jpeg" => ".jpeg",
                "text/csv" => ".csv",
                "text/plain" => ".txt",
                "application/json" => ".json",
                "application/zip" => ".zip",
                "text/html" => ".html",
                _ => "",
            };
            format!("fronde-download-{identifier:016x}{extension}")
        }
    };
    let path = directory.join(&name);
    let mut file = fronde_fs::private_options()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("Cannot create {}", path.display()))?;
    if let Err(error) = file.write_all(&bytes) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error).with_context(|| format!("Cannot write {}", path.display()));
    }
    let path = path.to_str().unwrap_or(&name).to_owned();
    fields.insert("path".into(), json!(&path));
    Ok(path)
}

fn group(name: &str) -> &str {
    name.split_once('_').map_or(name, |(prefix, _)| prefix)
}

fn write_tree(out: &mut impl Write, tools: &[Tool]) -> io::Result<()> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for tool in tools {
        groups
            .entry(group(&tool.name))
            .or_default()
            .push(tool.name.as_ref());
    }
    for (group, mut names) in groups {
        names.sort_unstable();
        writeln!(out, "{group}/")?;
        for (index, name) in names.iter().enumerate() {
            let branch = if index + 1 == names.len() {
                "└──"
            } else {
                "├──"
            };
            writeln!(out, "  {branch} {name}")?;
        }
    }
    Ok(())
}

fn write_description(out: &mut impl Write, tool: &Tool) -> io::Result<()> {
    if let Some(description) = &tool.description {
        writeln!(out, "{description}")?;
    }
    let schema = &tool.input_schema;
    let mut properties: Vec<_> = schema
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .collect();
    let required = schema.get("required").and_then(Value::as_array);
    let is_required =
        |name: &str| required.is_some_and(|keys| keys.iter().any(|key| key.as_str() == Some(name)));
    properties.sort_by_key(|(name, _)| !is_required(name));
    let signature = properties
        .iter()
        .map(|(name, property)| {
            let optional = if is_required(name) { "" } else { "?" };
            format!("{name}{optional}: {}", schema_type(property))
        })
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(out, "{}({signature})", tool.name)?;
    for (name, property) in properties {
        if let Some(description) = property["description"].as_str() {
            writeln!(out, "  {name}: {description}")?;
        }
    }
    Ok(())
}

fn schema_type(schema: &Value) -> String {
    if let Some(reference) = schema["$ref"].as_str() {
        return reference.rsplit('/').next().unwrap_or(reference).to_owned();
    }
    if let Some(values) = schema["enum"].as_array() {
        return values
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    if let Some(alternatives) = schema["anyOf"]
        .as_array()
        .or_else(|| schema["oneOf"].as_array())
    {
        return alternatives
            .iter()
            .map(schema_type)
            .collect::<Vec<_>>()
            .join(" | ");
    }
    match &schema["type"] {
        Value::String(kind) if kind == "array" => {
            let items = schema_type(&schema["items"]);
            if items.contains(" | ") {
                format!("({items})[]")
            } else {
                format!("{items}[]")
            }
        }
        Value::String(kind) => kind.clone(),
        Value::Array(types) => types
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" | "),
        _ => String::from("any"),
    }
}

fn no_answer(result: &Value) -> bool {
    let answer = &result["answers"][0];
    result["status"] == "answered"
        && answer["other"].as_str().is_none_or(|text| text.is_empty())
        && answer["selected"][0]
            .as_str()
            .is_some_and(|label| FREE_TEXT_CHOICES.contains(&label))
}

fn write_answer(out: &mut impl Write, result: &Value) -> Result<()> {
    let status = result["status"]
        .as_str()
        .context("expected a status from user_ask")?;
    if status != "answered" {
        let display = if status == "no_answer" {
            "declined"
        } else {
            status
        };
        writeln!(out, "{display}")?;
        return Ok(());
    }
    let answer = &result["answers"][0];
    if let Some(other) = answer["other"].as_str() {
        writeln!(out, "{other}")?;
    } else if let Some(selected) = answer["selected"].as_array() {
        for label in selected.iter().filter_map(Value::as_str) {
            writeln!(out, "{label}")?;
        }
    }
    if let Some(note) = answer["note"].as_str() {
        writeln!(out, "{note}")?;
    }
    Ok(())
}

fn write_json(out: &mut impl Write, value: &impl serde::Serialize) -> Result<()> {
    serde_json::to_writer(&mut *out, value)?;
    writeln!(out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_file_keeps_body_out_of_printed_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let mut result = json!({"filename": "../outside", "mime": "image/png", "body": "UE5H"});
        let path = save_browser_file("browser_screenshot", &mut result, directory.path()).unwrap();
        assert_eq!(Path::new(&path).parent(), Some(directory.path()));
        assert_eq!(Path::new(&path).extension().unwrap(), "png");
        assert_eq!(std::fs::read(&path).unwrap(), b"PNG");
        assert_eq!(result["path"], json!(path));
        assert!(result.get("body").is_none());
    }

    #[test]
    fn browser_download_uses_a_file_extension_from_the_mime_type() {
        let directory = tempfile::tempdir().unwrap();
        for (mime, extension) in [
            ("application/pdf", Some("pdf")),
            ("image/png", Some("png")),
            ("image/jpeg", Some("jpeg")),
            ("text/csv", Some("csv")),
            ("Text/Plain; charset=utf-8", Some("txt")),
            ("application/json", Some("json")),
            ("application/zip", Some("zip")),
            ("text/html", Some("html")),
            ("application/octet-stream", None),
        ] {
            let mut result = json!({"filename": "../outside.exe", "mime": mime, "body": "UE5H"});
            let path =
                save_browser_file("browser_download", &mut result, directory.path()).unwrap();
            let path = Path::new(&path);
            assert_eq!(path.parent(), Some(directory.path()));
            assert_eq!(path.extension().and_then(|value| value.to_str()), extension);
            assert_eq!(result["filename"], "../outside.exe");
            assert_eq!(result["mime"], mime);
            assert!(result.get("body").is_none());
        }
    }

    #[test]
    fn reports_compact_json_for_a_structured_tool_error() {
        let result = CallToolResult::error(vec![rmcp::model::ContentBlock::text(
            r#"{"error":{"detail":"choose another file"}}"#,
        )]);
        let error = tool_result("memory_add", result).unwrap_err();
        assert_eq!(error.to_string(), r#"{"detail":"choose another file"}"#);
    }

    #[test]
    fn validates_choice_labels_before_connecting() {
        for (choices, message) in [
            (vec!["One".into()], "two to four --choice"),
            (vec!["One".into(), " ".into()], "1 to 60 characters"),
            (vec!["One".into(), "é".repeat(61)], "1 to 60 characters"),
            (
                vec!["One".into(), " One ".into()],
                "different label for each --choice",
            ),
        ] {
            let error = question_arguments("Which one?", &choices).unwrap_err();
            assert!(error.to_string().contains(message), "{error}");
        }
    }

    #[test]
    fn prints_declined_for_a_button_without_an_answer() {
        let result = json!({"status": "no_answer"});
        let mut output = Vec::new();
        write_answer(&mut output, &result).unwrap();
        assert_eq!(output, b"declined\n");
    }

    #[test]
    fn describes_required_and_optional_parameters() {
        let tool = Tool::new(
            "memory_add",
            "Save a fact.",
            object(json!({
                "properties": {
                    "text": {"type": "string", "description": "Fact to save."},
                    "tags": {"type": "array", "items": {"type": "string"}},
                },
                "required": ["text"],
            }))
            .unwrap(),
        );
        let mut out = Vec::new();
        write_description(&mut out, &tool).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Save a fact.\nmemory_add(text: string, tags?: string[])\n  text: Fact to save.\n"
        );
    }

    #[test]
    fn groups_and_sorts_tree_by_first_underscore() {
        let tools = [
            "memory_search",
            "calendar_find_events",
            "memory_add",
            "status",
        ]
        .map(|name| Tool::new(name, "", Map::new()));
        let mut out = Vec::new();
        write_tree(&mut out, &tools).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "calendar/\n  └── calendar_find_events\nmemory/\n  ├── memory_add\n  └── memory_search\nstatus/\n  └── status\n"
        );
    }
}
