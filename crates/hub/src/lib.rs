//! Hub: tools, memory, tool sources and the MCP server.

/// Whether this build has the `testing` feature, whose test hooks a served Fronde must not
/// have: `fronde serve` refuses to start with it.
pub const TESTING: bool = cfg!(feature = "testing");

pub mod config;
pub mod exec;
pub mod guide;
pub mod integrations;
pub mod mcp;
pub mod memory;
pub mod opencode;
pub mod origin;
pub mod private;
pub mod routines;
pub mod schedules;
pub mod search;
pub mod services;
pub mod skills;
pub mod source;
pub mod stored;
pub mod threads;
pub mod tools;
pub mod upstream;
pub mod user;

use config::{Config, SourceConfig};
use fronde_db::DatabaseConnection;
use fronde_db::secret_store::SecretStore;
use fronde_requests::Requests;
use integrations::Integrations;
use memory::MemoryStore;
use memory::index::MemoryIndex;
use source::{Native, Supervisor, ToolSource};
use std::sync::Arc;
use threads::ThreadControl;
use tools::{Registry, meta_tools};
use upstream::Upstream;

/// Everything the hub serves, assembled from the configuration.
pub struct Hub {
    pub registry: Arc<Registry>,
    pub memory: Arc<MemoryStore>,
    pub sources: Supervisor,
    pub config: Config,
    /// Fronde's database (`fronde_db::open`), shared with the rest of the server.
    pub db: DatabaseConnection,
    /// The threads the `threads_*` tools drive, when the chat runs.
    pub threads: Option<Arc<dyn ThreadControl>>,
    pub requests: Option<Arc<Requests>>,
    /// The secret store that the cards use, or one of the hub's own without them: the gateway
    /// and the service tools keep services' credentials in it. `None` only for a configuration
    /// that names no master key.
    pub secrets: Option<Arc<SecretStore>>,
}

impl Hub {
    /// Offers `exec_in_folder`, which runs commands through `runner` in the folders the owner
    /// approves. Without the chat there is nobody to approve one: nothing is offered.
    pub fn offer_exec(&self, runner: Arc<dyn exec::Runner>) -> anyhow::Result<()> {
        let (Some(requests), Some(threads)) = (&self.requests, &self.threads) else {
            return Ok(());
        };
        let asking = user::Asking {
            requests: requests.clone(),
            threads: Some(threads.clone()),
        };
        let (def, handler) = exec::tool(self.db.clone(), asking, runner);
        self.registry.register(def, handler)
    }

    /// Open memory, register the hub's own tools, start `components` (one that fails is skipped
    /// with a warning, unless it is waiting for a stored secret: that one is tried again) and
    /// connect upstream servers in the background. With `requests` (the chat runs), the `user_*`
    /// tools ask the user through it; with `threads`, the `threads_*` tools let a thread's agent
    /// start and follow sub-agents; with both and `integrations`, `integrations_request_setup`
    /// lets a thread's agent ask the admin to set up a shipped component, which `search_tools`
    /// lists to the threads' agents.
    pub async fn start(
        config: Config,
        db: DatabaseConnection,
        components: Vec<Arc<dyn ToolSource>>,
        requests: Option<Arc<Requests>>,
        threads: Option<Arc<dyn ThreadControl>>,
        integrations: Option<Arc<dyn Integrations>>,
    ) -> anyhow::Result<Self> {
        Self::start_with_stdio(
            config,
            db,
            components,
            requests,
            threads,
            integrations,
            None,
        )
        .await
    }

    /// Start the hub with the server's confined launcher for command sources.
    pub async fn start_with_stdio(
        config: Config,
        db: DatabaseConnection,
        components: Vec<Arc<dyn ToolSource>>,
        requests: Option<Arc<Requests>>,
        threads: Option<Arc<dyn ThreadControl>>,
        integrations: Option<Arc<dyn Integrations>>,
        launcher: Option<Arc<dyn upstream::StdioLauncher>>,
    ) -> anyhow::Result<Self> {
        let dir = &config.data.dir;
        private::prepare_data_dir(dir)?;
        let memory = Arc::new(MemoryStore::open(
            &dir.join("memory"),
            &config.memory,
            config.data.timezone,
        )?);
        remove_legacy_index(dir);
        let index = Arc::new(MemoryIndex::new(db.clone()));
        index.reindex_all(memory.dir()).await?;

        let registry = Arc::new(Registry::new());
        let sources = Supervisor::new(registry.clone());
        // Set up from a card only where a card can be answered (the chat's requests) and where
        // the threads check the turn that asks: without them, a turn a sub-agent's result
        // started would not be refused.
        let integrations = integrations.filter(|_| requests.is_some() && threads.is_some());
        let mut own = meta_tools(
            &registry,
            integrations.clone(),
            threads.clone(),
            Some(db.clone()),
        );
        let asking = requests.as_ref().map(|requests| user::Asking {
            requests: requests.clone(),
            threads: threads.clone(),
        });
        let secrets = requests
            .as_ref()
            .and_then(|requests| requests.secrets())
            .map(|cards| cards.store().clone())
            .or_else(|| {
                let backends = config.master_key_backends().ok()?;
                Some(Arc::new(SecretStore::new(db.clone(), backends)))
            });
        own.extend(services::service_tools(
            &db,
            asking.clone(),
            secrets.clone(),
        ));
        let review = asking.map(|asking| (asking, dir.join("skills")));
        own.extend(memory::tools::with_proposals(
            memory.clone(),
            index,
            config.memory.git,
            review,
        ));
        // Upstream servers' forms go to the user.
        let asking = requests
            .as_ref()
            .map(|requests| upstream::Asking::new(requests.clone(), mcp::TOPIC.to_owned()));
        if let Some(requests) = &requests {
            if let Some(integrations) = integrations {
                own.extend(integrations::integration_tools(integrations::Setup {
                    requests: requests.clone(),
                    threads: threads.clone(),
                    integrations,
                    sources: sources.clone(),
                    registry: registry.clone(),
                    setting_up: integrations::SettingUp::default(),
                }));
            }
            if threads.is_some() {
                let asking = user::Asking {
                    requests: requests.clone(),
                    threads: threads.clone(),
                };
                if routines::enabled(&config) {
                    own.push(routines::tool(
                        db.clone(),
                        config.data.user.clone(),
                        asking.clone(),
                    ));
                }
                own.extend(schedules::tools(db.clone(), &config, asking));
            }
            own.extend(user::user_tools(requests.clone(), threads.clone()));
        }
        if let Some(threads) = &threads {
            own.extend(threads::thread_tools(threads.clone()));
        }
        sources.start_native(Native::new("hub", own));
        for component in components {
            let name = component.name().to_string();
            match sources.start(component).await {
                Err(e) if e.downcast_ref::<source::Waiting>().is_some() => {
                    tracing::warn!("{name}: not started yet, trying again: {e:#}");
                }
                Err(e) => tracing::warn!("{name}: skipped: {e:#}"),
                Ok(()) => {}
            }
        }
        // The master key's place is needed only by a server with stored secrets (a
        // configuration not read by `config::load` has none).
        let backends = if config
            .sources
            .iter()
            .any(|s| matches!(s, SourceConfig::Mcp(m) if m.uses_stored_secrets()))
        {
            Some(config.master_key_backends()?)
        } else {
            None
        };
        for source in &config.sources {
            if let SourceConfig::Mcp(m) = source {
                let mut upstream = Upstream::asking(m.clone(), asking.clone());
                if let Some(launcher) = &launcher {
                    upstream = upstream.with_launcher(launcher.clone());
                }
                if let Some(backends) = &backends {
                    upstream = upstream.reading_secrets_from(db.clone(), backends.clone());
                }
                sources.spawn(Arc::new(upstream));
            }
        }
        Ok(Self {
            registry,
            memory,
            sources,
            config,
            db,
            threads,
            requests,
            secrets,
        })
    }
}

/// Delete the memory index file of Fronde versions before the database (`index.sqlite`, and the
/// journal a crash may have left). It was a cache of the memory files, now in `fronde.db`.
fn remove_legacy_index(dir: &std::path::Path) {
    for name in ["index.sqlite", "index.sqlite-journal"] {
        let path = dir.join(name);
        match std::fs::remove_file(&path) {
            Ok(()) => tracing::info!(
                "deleted {}: the memory index is now in the database",
                path.display()
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                "cannot delete {}: {e}; it is no longer used, delete it by hand",
                path.display()
            ),
        }
    }
}
