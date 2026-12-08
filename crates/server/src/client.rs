use anyhow::{Context as _, Result, bail, ensure};
use clap::{Args, Subcommand};
use fronde_hub::mcp::COMMAND_LINE_CLIENT;
use fronde_hub::origin::Origin;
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
use std::time::Duration;

const FREE_TEXT_CHOICES: [&str; 2] = ["Answer in my own words", "No answer"];

#[derive(Args)]
pub struct Connection {
    /// Base URL of the hub. Overrides FRONDE_URL.
    #[arg(long)]
    url: Option<String>,
}

#[derive(Args)]
pub struct CallOptions {
    #[command(flatten)]
    connection: Connection,
    /// Maximum wait for the hub call, in seconds.
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u32).range(1..))]
    timeout: u32,
}

#[derive(Subcommand)]
pub enum Command {
    /// Find tools that match a need.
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
    /// Show a tool's input parameters.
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
    /// Print the bundled Python module.
    PythonModule,
}

type Client = RunningService<RoleClient, ClientConfig>;

impl Command {
    pub async fn run(&self) -> Result<()> {
        self.run_client().await.or_else(|error| {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::BrokenPipe)
                || error
                    .downcast_ref::<serde_json::Error>()
                    .is_some_and(|error| error.io_error_kind() == Some(io::ErrorKind::BrokenPipe))
            {
                Ok(())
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
            | Self::Run { options, .. } => (&options.connection, Some(options.timeout)),
            Self::Ask { connection, .. } => (connection, None),
            Self::PythonModule => {
                let mut output = io::stdout();
                output.write_all(include_bytes!("../fronde.py"))?;
                output.flush()?;
                return Ok(());
            }
        };
        let call = match self {
            Self::Run { tool, json, .. } => Some((tool.as_str(), arguments(json.as_deref())?)),
            Self::Ask {
                question, choices, ..
            } => Some(("user_ask", question_arguments(question, choices)?)),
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
                        .or_else(|| item["integration"].as_str());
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
                tools.retain(|tool| {
                    prefix
                        .as_ref()
                        .is_none_or(|prefix| group(&tool.name) == prefix)
                });
                tools.sort_by(|first, second| first.name.cmp(&second.name));
                if *json {
                    write_json(out, &tools)?;
                } else {
                    write_tree(out, &tools)?;
                }
                None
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
            Self::Run { json_output, .. }
            | Self::Ask {
                json: json_output, ..
            } => {
                let (name, arguments) = call.expect("tool call prepared before connecting");
                let (result, next) = call_tool(client, name, arguments).await?;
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
            Self::PythonModule => unreachable!("the module is printed without a connection"),
        };
        Ok(next)
    }
}

async fn connect(override_url: Option<&str>) -> Result<Client> {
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
        .push("mcp");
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
    let http = http.build()?;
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
