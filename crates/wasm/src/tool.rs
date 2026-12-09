//! The `tool` world: components that bring tools to the hub's registry.

use crate::api::Api;
use crate::host::{ComponentHost, HostState, Sandbox};
use crate::v0_1;
use crate::{ComponentSpec, Prepared};
use anyhow::{Context, bail, ensure};
use async_trait::async_trait;
use fronde_hub::source::Tool;
use fronde_hub::tools::{ToolDef, ToolHandler, ToolOutput};
use serde_json::Value;
use std::sync::Arc;
use wasmtime::Store;

const TOOLS_EXPORT: &str = "fronde:component/tools@";

/// A tool as a component declares it, whatever its interface version.
pub(crate) struct DeclaredTool {
    pub(crate) name: String,
    pub(crate) description: String,
    /// JSON text.
    pub(crate) input_schema: String,
    pub(crate) deferred: bool,
}

/// What a tool call returns, whatever the interface version.
pub(crate) struct CallOutput {
    /// JSON text, or plain text.
    pub(crate) value: String,
    pub(crate) next: Option<String>,
    pub(crate) is_error: bool,
}

/// The component's exports, through the bindings of the version it was built against.
enum Tools {
    V0_1(v0_1::tool::Tools),
}

impl Tools {
    async fn list(&self, store: &mut Store<HostState>) -> wasmtime::Result<Vec<DeclaredTool>> {
        match self {
            Self::V0_1(tools) => tools.list(store).await,
        }
    }

    async fn call(
        &self,
        store: &mut Store<HostState>,
        name: &str,
        arguments: &str,
    ) -> wasmtime::Result<CallOutput> {
        match self {
            Self::V0_1(tools) => tools.call(store, name, arguments).await,
        }
    }
}

/// A compiled tool component and the tools it declared when it loaded.
#[derive(Clone)]
pub struct LoadedComponent {
    inner: Arc<Loaded>,
}

struct Loaded {
    sandbox: Sandbox,
    exports: Tools,
    tools: Vec<ToolDef>,
}

impl LoadedComponent {
    /// Compile the component [`prepare`](crate::prepare) approved, check its imports and
    /// exports, and ask it for its tools.
    pub async fn load(host: &ComponentHost, prepared: Prepared) -> anyhow::Result<Self> {
        let (spec, sha256) = prepared.into_parts();
        Self::load_spec(host, spec, Some(&sha256)).await
    }

    /// Load a component with no approval and no check of its grants against a manifest: for
    /// tests only, which is why it exists only with the `testing` feature.
    #[cfg(feature = "testing")]
    pub async fn load_unapproved(
        host: &ComponentHost,
        spec: ComponentSpec,
    ) -> anyhow::Result<Self> {
        Self::load_spec(host, spec, None).await
    }

    async fn load_spec(
        host: &ComponentHost,
        spec: ComponentSpec,
        approved: Option<&str>,
    ) -> anyhow::Result<Self> {
        let component = host.compile(&spec, approved).await?;
        let api = Api::of(&component, host.engine(), &spec.name)?;
        let exports_tools = component
            .component_type()
            .exports(host.engine())
            .any(|(name, _)| name.starts_with(TOOLS_EXPORT));
        let (Some(api), true) = (api, exports_tools) else {
            bail!(
                "component {} does not export fronde:component/tools: build it for the fronde:component/tool world",
                spec.name
            );
        };
        let exports = match api {
            Api::V0_1 => Tools::V0_1(v0_1::tool::Tools::new(host.linker(), &component)?),
        };
        let prefixes = spec.tool_prefixes.clone();
        let sandbox = Sandbox::new(host, spec)?;
        let (mut store, out_of_cpu) = sandbox.store();
        let declared = sandbox
            .run(&out_of_cpu, exports.list(&mut store))
            .await
            .map_err(anyhow::Error::msg)?;
        let tools = declared
            .into_iter()
            .map(|t| {
                ensure!(
                    prefixes.iter().any(|p| t.name.starts_with(p.as_str())),
                    "component {} exports the tool {}, whose name starts with none of the \
                     tool_prefixes of its manifest ({})",
                    sandbox.name,
                    t.name,
                    prefixes.join(", ")
                );
                let input_schema = serde_json::from_str(&t.input_schema).with_context(|| {
                    format!(
                        "tool {} of {} has an invalid input schema",
                        t.name, sandbox.name
                    )
                })?;
                Ok(ToolDef {
                    name: t.name,
                    description: t.description,
                    input_schema,
                    deferred: t.deferred,
                    source: sandbox.name.clone(),
                })
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self {
            inner: Arc::new(Loaded {
                sandbox,
                exports,
                tools,
            }),
        })
    }

    pub fn name(&self) -> &str {
        &self.inner.sandbox.name
    }

    pub fn list_tools(&self) -> &[ToolDef] {
        &self.inner.tools
    }

    pub async fn call(&self, name: &str, args: &Value) -> ToolOutput {
        let Loaded {
            sandbox, exports, ..
        } = &*self.inner;
        let arguments = args.to_string();
        let (mut store, out_of_cpu) = sandbox.store();
        let call = exports.call(&mut store, name, &arguments);
        match sandbox.run(&out_of_cpu, call).await {
            Ok(out) => ToolOutput {
                value: serde_json::from_str(&out.value).unwrap_or(Value::String(out.value)),
                binary_body: None,
                next: out.next,
                is_error: out.is_error,
            },
            Err(message) => ToolOutput::error(message),
        }
    }

    /// The component's tools, each calling the component.
    pub fn tools(&self) -> Vec<Tool> {
        self.list_tools()
            .iter()
            .map(|def| {
                let handler: Arc<dyn ToolHandler> = Arc::new(Handler {
                    component: self.clone(),
                    tool: def.name.clone(),
                });
                (def.clone(), handler)
            })
            .collect()
    }
}

struct Handler {
    component: LoadedComponent,
    tool: String,
}

#[async_trait]
impl ToolHandler for Handler {
    async fn call(&self, args: Value) -> ToolOutput {
        self.component.call(&self.tool, &args).await
    }
}
