//! The hub as an MCP server: a view of the registry.

use crate::Hub;
use crate::guide::instructions;
use crate::tools::CallContext;
use crate::tools::ToolDef;
use fronde_requests::{Caller, ThreadId};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InitializeRequestParams, InitializeResult, ListToolsResult, PaginatedRequestParams,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;
use std::sync::Arc;

/// The stream where the user sees what outside clients ask: the main thread's.
pub const TOPIC: &str = "conversation";

pub const COMMAND_LINE_CLIENT: &str = "fronde-cli";

/// Who holds the bearer token of an HTTP request to `/mcp`, as the server's gate found it and
/// put it in the request's extensions. Without it, a caller is an outside client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum McpCaller {
    /// The agent of thread `id`, known by the token its process was given; `topic` is the
    /// thread's stream and `turn` the seq of its running turn's user message. Nothing else in a
    /// request (arguments, headers, `clientInfo`, `_meta`) names a thread.
    Thread {
        id: ThreadId,
        topic: String,
        turn: Option<u64>,
        core_memory_in_home: bool,
    },
    /// Any other MCP client, holding `server.token`.
    Outside,
}

#[derive(Clone)]
pub struct HubServer {
    hub: Arc<Hub>,
}

impl HubServer {
    pub fn new(hub: Arc<Hub>) -> Self {
        Self { hub }
    }
}

impl HubServer {
    /// rmcp's streamable HTTP server puts the request's `http::request::Parts` in the
    /// context's extensions, and the gate put its [`McpCaller`] in theirs. An outside client is
    /// named from the `clientInfo` it gave at initialisation.
    fn call_context(&self, context: &RequestContext<RoleServer>) -> CallContext {
        let holder = Self::token_holder(context)
            .cloned()
            .unwrap_or(McpCaller::Outside);
        let (caller, topic, turn) = match holder {
            McpCaller::Thread {
                id, topic, turn, ..
            } => (Caller::Thread(id), topic, turn),
            McpCaller::Outside => {
                let name = context
                    .peer
                    .peer_info()
                    .map(|info| info.client_info.name.trim().to_owned())
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| "MCP".to_owned());
                (Caller::Mcp(name), TOPIC.to_owned(), None)
            }
        };
        CallContext {
            caller,
            topic,
            turn,
            cancelled: context.ct.clone(),
        }
    }

    fn token_holder(context: &RequestContext<RoleServer>) -> Option<&McpCaller> {
        context
            .extensions
            .get::<http::request::Parts>()
            .and_then(|parts| parts.extensions.get::<McpCaller>())
    }

    fn is_command_line_client(context: &RequestContext<RoleServer>) -> bool {
        context
            .peer
            .peer_info()
            .is_some_and(|info| info.client_info.name == COMMAND_LINE_CLIENT)
    }

    /// Whether `caller` may start and drive sub-agents.
    async fn delegates(&self, caller: &Caller) -> bool {
        match (caller, &self.hub.threads) {
            (Caller::Thread(id), Some(threads)) => threads.delegation(*id).await.is_ok(),
            _ => false,
        }
    }

    /// The tools `context` is offered among `tools`.
    async fn offered(&self, context: &CallContext, tools: Vec<ToolDef>) -> Vec<ToolDef> {
        let delegates = self.delegates(&context.caller).await;
        tools
            .into_iter()
            .filter(|d| Self::offers(&d.name, &context.caller, delegates))
            .collect()
    }

    /// The hub's instructions for `context`, from the tools it is offered.
    async fn instructions_for(&self, context: &CallContext, core_memory_in_home: bool) -> String {
        let tools = self.offered(context, self.hub.registry.all()).await;
        let core = (!core_memory_in_home).then(|| self.hub.memory.core_now());
        instructions(&self.hub.config.data.user, &tools, core.as_ref())
    }

    /// Whether `caller` is offered the tool `name`: the `threads_*` and `integrations_*` tools
    /// and `exec_in_folder` only to a thread's agent, and those that start or drive sub-agents
    /// only to a thread that may still delegate. Each tool refuses the others' calls anyway.
    fn offers(name: &str, caller: &Caller, delegates: bool) -> bool {
        // Setting up an integration is for Fronde's own agents only.
        if name.starts_with("integrations_") || name == crate::exec::TOOL {
            return matches!(caller, Caller::Thread(_));
        }
        if !name.starts_with("threads_") {
            return true;
        }
        match caller {
            Caller::Thread(_) => delegates || !crate::threads::DELEGATING_TOOLS.contains(&name),
            Caller::Mcp(_) | Caller::Source(_) | Caller::Unknown(_) => false,
        }
    }
}

impl ServerHandler for HubServer {
    /// Without a caller, the instructions are an outside client's; [`Self::initialize`] gives
    /// each caller its own.
    fn get_info(&self) -> ServerConfig {
        let outside = Caller::Mcp(String::new());
        let tools: Vec<ToolDef> = self
            .hub
            .registry
            .all()
            .into_iter()
            .filter(|d| Self::offers(&d.name, &outside, false))
            .collect();
        let text = instructions(
            &self.hub.config.data.user,
            &tools,
            Some(&self.hub.memory.core_now()),
        );
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("fronde-hub", env!("CARGO_PKG_VERSION")))
            .with_instructions(text)
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        context.peer.set_peer_info(request.clone());
        let mut result = self.negotiate_initialize(&request)?;
        let caller = self.call_context(&context);
        let core_memory_in_home = matches!(
            Self::token_holder(&context),
            Some(McpCaller::Thread {
                core_memory_in_home: true,
                ..
            })
        );
        result.instructions = Some(self.instructions_for(&caller, core_memory_in_home).await);
        Ok(result)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let caller = self.call_context(&context);
        let definitions = if Self::is_command_line_client(&context) {
            self.hub.registry.all()
        } else {
            self.hub.registry.visible()
        };
        let tools = self
            .offered(&caller, definitions)
            .await
            .into_iter()
            .map(|d| {
                let schema = match d.input_schema {
                    Value::Object(m) => m,
                    _ => serde_json::Map::from_iter([(
                        "type".to_string(),
                        Value::String("object".into()),
                    )]),
                };
                Tool::new(d.name, d.description, schema)
            })
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request
            .arguments
            .map(Value::Object)
            .unwrap_or(Value::Object(Default::default()));
        let command_line = Self::is_command_line_client(&context);
        let tool = if request.name == "use_tool" {
            args["name"].as_str().unwrap_or(&request.name)
        } else {
            &request.name
        };
        // A download can click an element. Direct the caller to the command line before it runs.
        if !command_line && matches!(tool, "browser_screenshot" | "browser_download") {
            let error = crate::tools::ToolOutput::error(format!(
                "Run fronde run {tool} with the tool arguments to save the file and print its path."
            ));
            return Ok(CallToolResponse::Complete(CallToolResult::error(vec![
                ContentBlock::text(error.to_text()),
            ])));
        }
        let context = self.call_context(&context);
        let out = self
            .hub
            .registry
            .call_as(&context, &request.name, args)
            .await;
        let content = vec![ContentBlock::text(out.to_text())];
        let mut result = if out.is_error {
            CallToolResult::error(content)
        } else {
            CallToolResult::success(content)
        };
        if command_line
            && let Some(body) = out.binary_body
            && let Value::Object(mut fields) = out.value
        {
            fields.insert("body".into(), Value::String(body.into_string()));
            result.structured_content = Some(Value::Object(fields));
        }
        Ok(CallToolResponse::Complete(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{ToolOutput, typed_tool};
    use rmcp::ServiceExt;
    use rmcp::model::CallToolRequestParams;

    #[cfg(unix)]
    #[tokio::test]
    async fn start_creates_private_data_dir_and_tightens_existing() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        start_hub(&data).await;
        for p in ["", "memory", "memory/journal"] {
            assert_eq!(mode(&data.join(p)), 0o700, "{p}");
        }
        assert!(!data.join("index.sqlite").exists());
        assert_eq!(mode(&data.join("fronde.db")), 0o600);
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
        start_hub(&data).await;
        assert_eq!(mode(&data), 0o700);
    }

    #[tokio::test]
    async fn legacy_index_file_is_deleted() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        for name in ["index.sqlite", "index.sqlite-journal"] {
            std::fs::write(data.join(name), "an old index").unwrap();
        }
        std::fs::create_dir_all(data.join("memory")).unwrap();
        std::fs::write(data.join("memory/MEMORY.md"), "- has a cat named Tom\n").unwrap();
        let hub = start_hub(&data).await;
        assert!(!data.join("index.sqlite").exists());
        assert!(!data.join("index.sqlite-journal").exists());
        let found = hub
            .registry
            .call("memory_search", serde_json::json!({"query": "cat"}))
            .await;
        assert_eq!(found.value[0]["file"], "MEMORY.md", "{}", found.to_text());
    }

    async fn start_hub(dir: &std::path::Path) -> Arc<Hub> {
        let toml = format!(
            "[server]\ntoken = {{ env = \"UNUSED\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\nuser = \"alix\"\n[memory]\ngit = false\n",
            dir.display().to_string()
        );
        let config: crate::config::Config = toml::from_str(&toml).unwrap();
        crate::private::prepare_data_dir(dir).unwrap();
        let db = fronde_db::open(dir).await.unwrap();
        let hub = Hub::start(config, db, vec![], None, None, None)
            .await
            .unwrap();
        let (mut d, h) = typed_tool(
            "mcphub_secret_tool",
            "Hidden",
            true,
            |_: serde_json::Value| async { ToolOutput::ok(1) },
        );
        d.source = "mcphub".into();
        hub.registry.register(d, h).unwrap();
        Arc::new(hub)
    }

    #[tokio::test]
    async fn hub_tools_use_reserved_prefixes() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        let own: Vec<String> = hub
            .registry
            .all()
            .into_iter()
            .filter(|d| d.source == "hub")
            .map(|d| d.name)
            .collect();
        assert!(own.len() >= 5, "{own:?}");
        for name in own {
            assert!(
                crate::config::RESERVED_TOOL_PREFIXES
                    .iter()
                    .any(|p| name.starts_with(p)),
                "{name} needs a reserved prefix"
            );
        }
    }

    async fn connect_as(
        hub: Arc<Hub>,
        name: &str,
    ) -> rmcp::service::RunningService<rmcp::RoleClient, rmcp::model::ClientConfig> {
        let (a, b) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let running = HubServer::new(hub).serve(a).await.unwrap();
            let _ = running.waiting().await;
        });
        let info = rmcp::model::ClientConfig::new(
            rmcp::model::ClientCapabilities::default(),
            Implementation::new(name, "1"),
        );
        info.serve(b).await.unwrap()
    }

    async fn connect(
        hub: Arc<Hub>,
    ) -> rmcp::service::RunningService<rmcp::RoleClient, rmcp::model::ClientConfig> {
        connect_as(hub, "test").await
    }

    #[tokio::test]
    async fn instructions_reach_the_client() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        hub.memory
            .add(
                crate::memory::MemoryFile::Memory,
                "likes tea",
                chrono::Utc::now(),
            )
            .await
            .unwrap();
        let client = connect(hub).await;
        let info = client.peer_info().unwrap();
        let text = info.instructions.clone().unwrap();
        assert!(text.contains("mcphub: mcphub_secret_tool"), "{text}");
        assert!(text.contains("- likes tea"), "{text}");
        assert_eq!(info.server_info.as_ref().unwrap().name, "fronde-hub");
    }

    #[tokio::test]
    async fn list_tools_shows_visible_only() {
        let dir = tempfile::tempdir().unwrap();
        let client = connect(start_hub(dir.path()).await).await;
        let names: Vec<String> = client
            .list_all_tools()
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        for n in ["memory_add", "memory_search", "search_tools", "use_tool"] {
            assert!(names.contains(&n.to_string()), "{n} missing from {names:?}");
        }
        assert!(!names.contains(&"mcphub_secret_tool".to_string()));
    }

    #[tokio::test]
    async fn a_scoped_search_over_mcp_does_not_switch_sources_after_removal() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        for source in ["work", "personal"] {
            let tools = ["delete_event", "list_events", "sync_events"].map(|tool| {
                typed_tool(&format!("{source}_{tool}"), "", true, |_: Value| async {
                    panic!("search must not execute a tool")
                })
            });
            hub.registry.replace_source(source, tools.into());
        }
        let client = connect(hub.clone()).await;
        let search = async |need: &str| {
            let args = serde_json::json!({"need": need});
            let request = CallToolRequestParams::new("search_tools")
                .with_arguments(args.as_object().unwrap().clone());
            let response = client.call_tool(request).await.unwrap();
            assert_ne!(response.is_error, Some(true));
            serde_json::from_str::<Value>(&response.content[0].as_text().unwrap().text).unwrap()
        };
        let needs = [
            ("work: supprimer un événement", "work_delete_event"),
            ("work: événements", "work_list_events"),
            ("work: please delete event", "work_delete_event"),
            ("work: sync events", "work_sync_events"),
            ("work: delete_event", "work_delete_event"),
            ("work : delete event", "work_delete_event"),
            ("work_delete_event", "work_delete_event"),
            ("WORK_LIST_EVENTS", "work_list_events"),
        ];
        for (need, expected) in needs {
            let found = search(need).await;
            assert_eq!(found["result"][0]["name"], expected, "{need}");
            assert!(
                found["result"][0]["input_schema"].is_object(),
                "{need}: {found}"
            );
            assert!(
                found["result"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|tool| tool["name"].as_str().unwrap().starts_with("work_")),
                "{need}: {found}"
            );
        }
        hub.registry.replace_source("work", vec![]);
        for (need, _) in needs {
            assert_eq!(
                search(need).await["result"],
                serde_json::json!([]),
                "{need}"
            );
        }
    }

    #[tokio::test]
    async fn command_line_client_lists_deferred_tools() {
        let dir = tempfile::tempdir().unwrap();
        let client = connect_as(start_hub(dir.path()).await, COMMAND_LINE_CLIENT).await;
        let tools = client.list_all_tools().await.unwrap();
        assert!(tools.iter().any(|tool| tool.name == "mcphub_secret_tool"));
    }

    #[tokio::test]
    async fn only_command_line_clients_receive_browser_files() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        for tool in ["browser_screenshot", "browser_download"] {
            let (definition, handler) =
                typed_tool(tool, "Return a file.", true, |_: Value| async {
                    let mut output = ToolOutput::ok(serde_json::json!({"mime": "image/png"}));
                    output.binary_body = Some("UE5H".into());
                    output
                });
            hub.registry.register(definition, handler).unwrap();
        }
        let other = connect(hub.clone()).await;
        let command_line = connect_as(hub, COMMAND_LINE_CLIENT).await;
        for tool in ["browser_screenshot", "browser_download"] {
            for request in [
                CallToolRequestParams::new(tool),
                CallToolRequestParams::new("use_tool").with_arguments(serde_json::Map::from_iter(
                    [
                        ("name".into(), Value::String(tool.into())),
                        ("arguments".into(), serde_json::json!({})),
                    ],
                )),
            ] {
                let result = other.call_tool(request.clone()).await.unwrap();
                assert_eq!(result.is_error, Some(true));
                assert!(result.structured_content.is_none());
                let content = result.content[0].as_text().unwrap();
                assert!(content.text.contains(&format!("fronde run {tool}")));
                assert!(!content.text.contains("UE5H"));

                let result = command_line.call_tool(request).await.unwrap();
                assert_ne!(result.is_error, Some(true));
                assert_eq!(result.structured_content.unwrap()["body"], "UE5H");
                assert!(!result.content[0].as_text().unwrap().text.contains("UE5H"));
            }
        }
    }

    #[tokio::test]
    async fn call_tool_roundtrip_memory_add() {
        let dir = tempfile::tempdir().unwrap();
        let client = connect(start_hub(dir.path()).await).await;
        let args = serde_json::json!({"file": "memory", "text": "owns a bike"})
            .as_object()
            .unwrap()
            .clone();
        let r = client
            .call_tool(CallToolRequestParams::new("memory_add").with_arguments(args))
            .await
            .unwrap();
        assert_ne!(r.is_error, Some(true));
        let text = match &r.content[0] {
            rmcp::model::ContentBlock::Text(t) => t.text.clone(),
            other => panic!("{other:?}"),
        };
        assert!(text.contains("\"file\":\"MEMORY.md\""), "{text}");
        assert!(
            std::fs::read_to_string(dir.path().join("memory/MEMORY.md"))
                .unwrap()
                .contains("owns a bike")
        );
    }

    #[tokio::test]
    async fn outside_caller_is_named_from_its_client_info() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        let (d, h) = crate::tools::typed_tool_with_context(
            "test_whoami",
            "Who calls.",
            true,
            |context: CallContext, _: serde_json::Value| async move {
                ToolOutput::ok(serde_json::json!({
                    "caller": context.caller.id(),
                    "topic": context.topic,
                    "turn": context.turn,
                }))
            },
        );
        hub.registry.register(d, h).unwrap();
        let (a, b) = tokio::io::duplex(1 << 16);
        tokio::spawn(async move {
            let running = HubServer::new(hub).serve(a).await.unwrap();
            let _ = running.waiting().await;
        });
        let mut info = rmcp::model::ClientConfig::default();
        info.client_info = Implementation::new("Codex", "1.0");
        let client = info.serve(b).await.unwrap();
        // Through use_tool too: the context follows the call.
        let args = serde_json::json!({"name": "test_whoami", "arguments": {}})
            .as_object()
            .unwrap()
            .clone();
        let r = client
            .call_tool(CallToolRequestParams::new("use_tool").with_arguments(args))
            .await
            .unwrap();
        let text = match &r.content[0] {
            rmcp::model::ContentBlock::Text(t) => t.text.clone(),
            other => panic!("{other:?}"),
        };
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value["result"],
            serde_json::json!({
                "caller": "mcp:Codex",
                "topic": "conversation",
                "turn": null,
            })
        );
    }

    #[tokio::test]
    async fn outside_client_named_like_fronde_is_still_outside() {
        let dir = tempfile::tempdir().unwrap();
        let hub = start_hub(dir.path()).await;
        let (d, h) = crate::tools::typed_tool_with_context(
            "test_whoami",
            "Who calls.",
            false,
            |context: CallContext, _: serde_json::Value| async move {
                ToolOutput::ok(serde_json::json!({
                    "caller": context.caller.id(),
                    "turn": context.turn,
                }))
            },
        );
        hub.registry.register(d, h).unwrap();
        for name in ["assistant", "Fronde", "Assistant"] {
            let (a, b) = tokio::io::duplex(1 << 16);
            let server = HubServer::new(hub.clone());
            tokio::spawn(async move {
                let running = server.serve(a).await.unwrap();
                let _ = running.waiting().await;
            });
            let mut info = rmcp::model::ClientConfig::default();
            info.client_info = Implementation::new(name, "1.0");
            let client = info.serve(b).await.unwrap();
            let r = client
                .call_tool(CallToolRequestParams::new("test_whoami"))
                .await
                .unwrap();
            let text = match &r.content[0] {
                rmcp::model::ContentBlock::Text(t) => t.text.clone(),
                other => panic!("{other:?}"),
            };
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            // Only a thread's token makes a caller a thread, never a name.
            assert_eq!(
                value["result"],
                serde_json::json!({"caller": format!("mcp:{name}"), "turn": null}),
                "{name}"
            );
        }
    }

    /// Records each request's end.
    #[derive(Default)]
    struct Closes(std::sync::Mutex<Vec<(u64, fronde_protocol::Outcome)>>);

    #[async_trait::async_trait]
    impl fronde_requests::Journal for Closes {
        async fn announce(
            &self,
            _topic: &str,
            id: u64,
            _card: &fronde_protocol::Card,
            _caller: &fronde_requests::Caller,
        ) -> anyhow::Result<u64> {
            Ok(id)
        }

        async fn close(
            &self,
            _topic: &str,
            id: u64,
            outcome: &fronde_protocol::Outcome,
            _by: Option<&str>,
        ) -> anyhow::Result<()> {
            self.0.lock().unwrap().push((id, outcome.clone()));
            Ok(())
        }
    }

    #[tokio::test]
    async fn cancelled_call_closes_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let toml = format!(
            "[server]\ntoken = {{ env = \"UNUSED\" }}\n[data]\ndir = {:?}\ntimezone = \"Europe/Paris\"\nuser = \"alix\"\n[memory]\ngit = false\n",
            data.display().to_string()
        );
        let config: crate::config::Config = toml::from_str(&toml).unwrap();
        crate::private::prepare_data_dir(&data).unwrap();
        let db = fronde_db::open(&data).await.unwrap();
        let closes = Arc::new(Closes::default());
        let requests = fronde_requests::Requests::open(db.clone(), closes.clone())
            .await
            .unwrap();
        let hub = Arc::new(
            Hub::start(config, db, vec![], Some(requests), None, None)
                .await
                .unwrap(),
        );
        let client = connect(hub).await;
        let args = serde_json::json!({"questions": [{
            "question": "Laquelle ?",
            "header": "Appli",
            "options": [
                {"label": "Mealie", "description": "Recettes"},
                {"label": "Seerr", "description": "Films"},
            ],
        }]});
        let call = client.peer().call_tool_once(
            CallToolRequestParams::new("user_ask")
                .with_arguments(args.as_object().unwrap().clone()),
        );
        // The client gives up: dropping the call sends `notifications/cancelled`.
        let given_up = tokio::time::timeout(std::time::Duration::from_millis(300), call).await;
        assert!(given_up.is_err(), "the call should still be waiting");
        let closed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                if let Some(closed) = closes.0.lock().unwrap().first().cloned() {
                    return closed;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the card stayed open");
        assert_eq!(closed.1, fronde_protocol::Outcome::Cancelled);
    }

    #[tokio::test]
    async fn unknown_tool_is_tool_error_not_protocol_error() {
        let dir = tempfile::tempdir().unwrap();
        let client = connect(start_hub(dir.path()).await).await;
        let r = client
            .call_tool(CallToolRequestParams::new("nope"))
            .await
            .unwrap();
        assert_eq!(r.is_error, Some(true));
    }
}
