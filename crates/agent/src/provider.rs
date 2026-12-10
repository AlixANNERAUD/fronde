//! What sets one agent provider apart from another over ACP, as data: how the session's MCP header
//! carries the hub's token, what the session's `_meta` asks of the adapter, the mode a session
//! is put in once open, the variable its sign-in token goes in, which permission options a card
//! may offer, where its program is installed for the sandbox to grant, and where its agent says
//! how much of the subscription is used.
//!
//! Claude ([`Provider::CLAUDE`], through `@agentclientprotocol/claude-agent-acp`), Codex
//! ([`Provider::CODEX`]), Antigravity ([`Provider::AGY`]) and OpenCode ([`Provider::OPENCODE`])
//! each have a profile.
//! `[agent]` holds the settings they share and Claude's command.

use crate::usage::UsageSource;
use serde_json::json;

/// Claude Code's own tool that asks the user questions: the adapter turns it into a form
/// elicitation, which becomes a card. Enabled, never allowed up front, so that every use goes
/// through the adapter's permission check, which is where it asks.
pub const ASK_USER_QUESTION: &str = "AskUserQuestion";

/// The Codex adapter's program, looked up on the agent's `PATH`: `mise run agent` and the
/// container image put it there.
pub const CODEX_COMMAND: &str = "codex-acp";

pub const ANTIGRAVITY_COMMAND: &str = "agy";

/// OpenCode's program, which speaks ACP with `opencode acp`: `mise run agent` and the container
/// image put it on the agent's `PATH`.
pub const OPENCODE_COMMAND: &str = "opencode";

/// One provider's profile. Data, not a trait: a provider differs from another in what it is told
/// and what Fronde accepts from it, not in how the ACP client works.
#[derive(Debug, PartialEq, Eq)]
pub struct Provider {
    /// As `threads.provider` stores it, and as `threads_start` names it.
    pub id: &'static str,
    /// The product's name, as the chat shows it.
    pub name: &'static str,
    /// How the session's MCP header towards the hub carries the token.
    pub hub_header: HubHeader,
    /// The session's `_meta` on `session/new` and `session/resume`.
    pub session_meta: SessionMeta,
    /// The mode a session is put in once opened or resumed, through `session/set_mode`.
    pub mode_after_open: Option<&'static str>,
    /// The variable the provider reads its sign-in token from: where `[agent] oauth_token` goes.
    pub sign_in_env: Option<&'static str>,
    /// Every variable its agent may sign in with, `sign_in_env` included: `[agent] env` never
    /// sets them, and an agent never inherits them from Fronde (`fronde_hub::config::sign_in_vars`
    /// lists the same).
    pub sign_in_vars: &'static [&'static str],
    /// The prefixes of the variables that choose where and how its agent signs in (its API's
    /// address, another cloud): likewise never set nor inherited
    /// (`fronde_hub::config::sign_in_prefixes`).
    pub sign_in_prefixes: &'static [&'static str],
    /// Which permission options a card may offer.
    pub permissions: PermissionRules,
    /// What the sandbox grants for the provider's program to run.
    pub install: Install,
    /// Where Fronde writes files in the thread's home.
    pub home_files: Option<HomeFiles>,
    /// Where its agent says how much of the subscription's windows is used.
    pub usage: UsageSource,
    /// Whether work can start without an owner message.
    pub background_turns: bool,
    /// The agent serves HTTP on a loopback TCP port for itself, with the password in this
    /// variable. Fronde sets a new password at each start, and the sandbox gives the agent one
    /// port to listen on.
    pub server_password_env: Option<&'static str>,
}

/// What Fronde writes for a thread's agent at each start: the instructions (the persona,
/// `USER.md` and `MEMORY.md`) and a copy of the skills, at paths relative to the thread's home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomeFiles {
    pub instructions: Instructions,
    pub skills: Skills,
    pub settings_to_remove: &'static [&'static str],
}

/// Where Fronde installs skills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skills {
    ThreadHome(&'static str),
    AccountHome(&'static str),
}

/// Where a thread's instructions go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instructions {
    /// A file the agent reads at start, relative to the thread's home.
    File(&'static str),
    /// The session's system prompt. Codex reads its global instructions from its home, which
    /// an account's threads share; its adapter turns the system prompt into the session's
    /// developer instructions, which are the thread's own.
    SystemPrompt,
    /// A file in the thread's home that holds the system prompt too, named in the agent's
    /// configuration: OpenCode takes no system prompt over ACP.
    PromptFile(&'static str),
}

/// How a spawned agent receives the hub token in its session's MCP header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HubHeader {
    /// `Bearer ${VAR}`, which the agent expands from its environment: Claude Code does, and the
    /// Claude adapter puts the header on Claude Code's command line, which every user can read.
    Expanded,
    /// No MCP server in the session: the agent's own configuration declares the hub, and reads
    /// the token from its environment. The Codex adapter would send a header given over ACP to
    /// Codex as it is, and Codex does not expand it.
    Configured,
    /// A literal bearer token over ACP.
    Literal,
}

impl HubHeader {
    /// The `Authorization` header's value for an agent whose environment holds the token in
    /// `var`; `None` when the session declares no hub.
    pub fn value(self, var: &str, token: &str) -> Option<String> {
        match self {
            Self::Expanded => Some(format!("Bearer ${{{var}}}")),
            Self::Configured => None,
            Self::Literal => Some(format!("Bearer {token}")),
        }
    }
}

/// What the session's `_meta` holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMeta {
    /// Nothing: the adapter gets no `_meta`.
    None,
    /// The Claude adapter's options: see [`claude_session_meta`].
    Claude,
    Antigravity,
}

impl SessionMeta {
    /// The options to send when a session opens or resumes.
    pub fn build(self, system_prompt: &str) -> Option<serde_json::Map<String, serde_json::Value>> {
        match self {
            Self::None => None,
            Self::Claude => Some(claude_session_meta()),
            Self::Antigravity => {
                let value = json!({"systemPrompt": {"append": system_prompt}});
                Some([("antigravity".to_owned(), value)].into_iter().collect())
            }
        }
    }
}

/// Which permission options a card may offer: one-time options always (but on a mode switch),
/// lasting ones only those `lasting` knows, and on a tool call that switches the session's mode
/// only `mode_switch_options`. A provider whose options Fronde has not read gets
/// [`PermissionRules::NONE`]: no lasting option, and no option at all on a mode switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PermissionRules {
    /// The prefix of option ids that switch the session's mode, caught even when the request
    /// does not say its tool's kind.
    pub mode_switch_prefix: Option<&'static str>,
    /// The only options offered on a tool call that switches the session's mode.
    pub mode_switch_options: &'static [&'static str],
    /// The lasting options Fronde knows the reach of.
    pub lasting: Lasting,
}

impl PermissionRules {
    /// Nothing lasting, nothing on a mode switch.
    pub const NONE: Self = Self {
        mode_switch_prefix: None,
        mode_switch_options: &[],
        lasting: Lasting::None,
    };

    /// Whether an option id names a mode switch.
    pub fn switches_mode(&self, id: &str) -> bool {
        self.mode_switch_prefix
            .is_some_and(|prefix| id.starts_with(prefix))
    }
}

/// Which lasting options only add an allow rule whose reach Fronde knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasting {
    /// None: every lasting option is left out.
    None,
    /// The Claude adapter's: see [`claude_lasting`].
    Claude,
}

impl Lasting {
    /// Whether the lasting option `id`, on the tool named `tool`, may be offered.
    pub fn allows(self, tool: Option<&str>, id: &str) -> bool {
        match self {
            Self::None => false,
            Self::Claude => claude_lasting(tool, id),
        }
    }
}

/// What the sandbox grants for the provider's program to run, besides the `PATH`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    /// The topmost `node_modules` above the program's canonical path, so that an npm adapter
    /// can load the CLI it drives; else the program's directory.
    NodeModules,
    /// The program's directory: a native binary.
    Directory,
}

impl Provider {
    /// Claude Code through `@agentclientprotocol/claude-agent-acp` (0.107.0, locked in
    /// `agent/package-lock.json`).
    pub const CLAUDE: Self = Self {
        id: "claude",
        name: "Claude",
        hub_header: HubHeader::Expanded,
        session_meta: SessionMeta::Claude,
        // The Claude Code adapter starts sessions in `auto`; `default` asks before acting.
        mode_after_open: Some("default"),
        sign_in_env: Some("CLAUDE_CODE_OAUTH_TOKEN"),
        sign_in_vars: &[
            "CLAUDE_CODE_OAUTH_TOKEN",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "AWS_BEARER_TOKEN_BEDROCK",
        ],
        sign_in_prefixes: &[
            "ANTHROPIC_",
            "CLAUDE_CODE_USE_",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_OAUTH_",
            "CLAUDE_CODE_API_KEY_",
            "CLAUDE_CODE_CLIENT_",
        ],
        permissions: PermissionRules {
            mode_switch_prefix: Some(CLAUDE_EXIT_PLAN),
            mode_switch_options: CLAUDE_MODE_SWITCH_OPTIONS,
            lasting: Lasting::Claude,
        },
        install: Install::NodeModules,
        home_files: Some(HomeFiles {
            instructions: Instructions::File(".claude/CLAUDE.md"),
            skills: Skills::ThreadHome(".claude/skills"),
            settings_to_remove: &[".claude/settings.json", ".claude/settings.local.json"],
        }),
        usage: UsageSource::ClaudeRateLimitMeta,
        background_turns: true,
        server_password_env: None,
    };

    /// Codex through `@agentclientprotocol/codex-acp` (2.13.0, with `@openai/codex` 0.172.0,
    /// locked in `agent/package-lock.json`), signed in to a ChatGPT subscription by device code.
    pub const CODEX: Self = Self {
        id: "codex",
        name: "Codex",
        hub_header: HubHeader::Configured,
        session_meta: SessionMeta::None,
        // Codex's own sandbox off and no approval prompt: Fronde's confinement wraps the
        // process, and a sandbox inside it needs what the confinement denies.
        mode_after_open: Some(CODEX_MODE),
        // A ChatGPT sign-in is a file in the account's Codex home, not a variable.
        sign_in_env: None,
        sign_in_vars: &["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"],
        sign_in_prefixes: &[
            "OPENAI_",
            "CODEX_",
            "DEFAULT_AUTH_REQUEST",
            "MODEL_PROVIDER",
            "APP_SERVER_LOGS",
        ],
        permissions: PermissionRules::NONE,
        install: Install::NodeModules,
        home_files: Some(HomeFiles {
            instructions: Instructions::SystemPrompt,
            skills: Skills::ThreadHome(".agents/skills"),
            // Codex reads its user configuration from the account's home, which Fronde writes.
            settings_to_remove: &[],
        }),
        usage: UsageSource::CodexAppServer,
        background_turns: true,
        server_password_env: None,
    };

    pub const AGY: Self = Self {
        id: "agy",
        name: "Antigravity",
        hub_header: HubHeader::Literal,
        session_meta: SessionMeta::Antigravity,
        mode_after_open: Some("default"),
        sign_in_env: None,
        sign_in_vars: &[
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_APPLICATION_CREDENTIALS",
        ],
        sign_in_prefixes: &[
            "GEMINI_",
            "GOOGLE_",
            "AGY_",
            "ANTIGRAVITY_",
            "JETSKI_",
            "CLOUDSDK_",
            "CLOUD_CODE_",
        ],
        permissions: PermissionRules::NONE,
        install: Install::Directory,
        home_files: Some(HomeFiles {
            instructions: Instructions::SystemPrompt,
            skills: Skills::AccountHome("config/skills"),
            settings_to_remove: &[],
        }),
        usage: UsageSource::None,
        background_turns: false,
        server_password_env: None,
    };

    /// OpenCode (`opencode-ai` 1.19.6, locked in `agent/package-lock.json`) through its own
    /// `opencode acp`, on the model providers of its account: API keys or OpenCode's sign-ins.
    pub const OPENCODE: Self = Self {
        id: "opencode",
        name: "OpenCode",
        // Fronde's configuration declares the hub and reads the token from the environment.
        hub_header: HubHeader::Configured,
        session_meta: SessionMeta::None,
        // OpenCode's modes are its agents: `build` runs tools, `plan` refuses edits. A resumed
        // session may come back in another one.
        mode_after_open: Some("build"),
        sign_in_env: None,
        // Its keys have the names of each model provider: its configuration reads only those of
        // the account's, and enables no other model provider.
        sign_in_vars: &[],
        sign_in_prefixes: &["OPENCODE_"],
        // `once` and `reject`: the reach of its `always` is not read.
        permissions: PermissionRules::NONE,
        install: Install::NodeModules,
        home_files: Some(HomeFiles {
            instructions: Instructions::PromptFile(".fronde/instructions.md"),
            skills: Skills::ThreadHome(".agents/skills"),
            settings_to_remove: &[],
        }),
        usage: UsageSource::None,
        background_turns: true,
        server_password_env: Some("OPENCODE_SERVER_PASSWORD"),
    };

    /// A provider Fronde knows nothing of yet, the start of a new profile: no `_meta`, no mode
    /// set, no sign-in variable, nothing lasting, nothing on a mode switch, a native binary, no
    /// usage reading, no turn without the owner.
    pub const fn bare(id: &'static str) -> Self {
        Self {
            id,
            name: id,
            hub_header: HubHeader::Expanded,
            session_meta: SessionMeta::None,
            mode_after_open: None,
            sign_in_env: None,
            sign_in_vars: &[],
            sign_in_prefixes: &[],
            permissions: PermissionRules::NONE,
            install: Install::Directory,
            home_files: None,
            usage: UsageSource::None,
            background_turns: false,
            server_password_env: None,
        }
    }

    /// The providers a thread may run on.
    pub const ALL: [&'static Provider; 4] =
        [&Self::CLAUDE, &Self::CODEX, &Self::AGY, &Self::OPENCODE];

    /// The configured provider named `id`.
    pub fn named(id: &str) -> Option<&'static Provider> {
        Self::ALL.into_iter().find(|provider| provider.id == id)
    }
}

/// The Codex adapter's mode with Codex's sandbox off and approvals never asked, which it also
/// starts in when `INITIAL_AGENT_MODE` names it.
pub const CODEX_MODE: &str = "agent-full-access";

/// The prefix of the Claude adapter's options for leaving plan mode, which name the mode the
/// session switches to.
const CLAUDE_EXIT_PLAN: &str = "exit-plan-";

/// The only options a card offers on a tool call that switches the session's mode: the Claude
/// adapter's "leave plan mode and keep asking" and "no". Any other may switch to a mode that asks
/// less (auto mode, accepting every edit, bypassing permissions), which must never be one tap
/// away.
const CLAUDE_MODE_SWITCH_OPTIONS: &[&str] = &["exit-plan-default", "reject"];

/// Whether a lasting option of the Claude ACP adapter (0.107.0, `permissions/options/`) only
/// adds an allow rule for the tool at hand: `allow-with-updates` on Read, Glob and Grep (reading
/// during the session), Bash and PowerShell (a command prefix and the directories it names),
/// WebFetch (a domain), SandboxNetworkAccess (a host) and an MCP tool (that tool), and the Skill
/// options. Never on Edit, Write or NotebookEdit, where the same id may also switch the session
/// to accepting every edit, nor anywhere Fronde does not know what it grants.
fn claude_lasting(tool: Option<&str>, id: &str) -> bool {
    match id {
        "allow-with-updates" => tool.is_some_and(|tool| {
            matches!(
                tool,
                "Read"
                    | "Glob"
                    | "Grep"
                    | "Bash"
                    | "PowerShell"
                    | "WebFetch"
                    | "SandboxNetworkAccess"
            ) || tool.starts_with("mcp__")
        }),
        "allow-skill-exact" | "allow-skill-prefix" => tool == Some("Skill"),
        _ => false,
    }
}

/// Allow the shell, file, search and web tools up front. Keep sub-agent work in Fronde's
/// thread pool. Questions still go through the form permission check.
fn claude_session_meta() -> serde_json::Map<String, serde_json::Value> {
    let built_in_tools = [
        "Bash",
        "Read",
        "Write",
        "Edit",
        "NotebookEdit",
        "Glob",
        "Grep",
        "WebFetch",
        "WebSearch",
        "TaskStop",
        "Monitor",
        "ToolSearch",
        "TodoWrite",
        "TaskCreate",
        "TaskGet",
        "TaskList",
        "TaskUpdate",
        "Skill",
    ];
    let allowed: Vec<_> = ["mcp__fronde"].into_iter().chain(built_in_tools).collect();
    let tools: Vec<_> = built_in_tools
        .into_iter()
        .chain([ASK_USER_QUESTION])
        .collect();
    let serde_json::Value::Object(meta) = json!({
        "claudeCode": {"options": {
            "tools": tools,
            "allowedTools": allowed,
            "disallowedTools": ["Agent", "Task"],
            "settingSources": ["user"],
            "strictMcpConfig": true,
            "allowDangerouslySkipPermissions": false,
        }},
    }) else {
        unreachable!("the literal is an object")
    };
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_session_meta_is_unchanged() {
        let meta = Provider::CLAUDE.session_meta.build("").unwrap();
        assert_eq!(
            serde_json::to_string(&meta).unwrap(),
            r#"{"claudeCode":{"options":{"tools":["Bash","Read","Write","Edit","NotebookEdit","Glob","Grep","WebFetch","WebSearch","TaskStop","Monitor","ToolSearch","TodoWrite","TaskCreate","TaskGet","TaskList","TaskUpdate","Skill","AskUserQuestion"],"allowedTools":["mcp__fronde","Bash","Read","Write","Edit","NotebookEdit","Glob","Grep","WebFetch","WebSearch","TaskStop","Monitor","ToolSearch","TodoWrite","TaskCreate","TaskGet","TaskList","TaskUpdate","Skill"],"disallowedTools":["Agent","Task"],"settingSources":["user"],"strictMcpConfig":true,"allowDangerouslySkipPermissions":false}}}"#
        );
    }

    /// What `acp.rs`, `permission.rs` and `confine.rs` hard-coded for Claude before the profile.
    #[test]
    fn claude_profile_holds_what_was_hard_coded() {
        let claude = &Provider::CLAUDE;
        assert_eq!(claude.id, "claude");
        assert_eq!(
            claude.hub_header.value("FRONDE_HUB_TOKEN", "").as_deref(),
            Some("Bearer ${FRONDE_HUB_TOKEN}")
        );
        assert_eq!(claude.mode_after_open, Some("default"));
        assert_eq!(claude.sign_in_env, Some("CLAUDE_CODE_OAUTH_TOKEN"));
        assert_eq!(claude.install, Install::NodeModules);
        assert_eq!(claude.usage, UsageSource::ClaudeRateLimitMeta);
        let rules = claude.permissions;
        assert_eq!(rules.mode_switch_prefix, Some("exit-plan-"));
        assert_eq!(rules.mode_switch_options, ["exit-plan-default", "reject"]);
        assert!(rules.switches_mode("exit-plan-auto"));
        assert!(!rules.switches_mode("allow-once"));
        // The allowlist of lasting options, as B4 left it.
        assert_eq!(rules.lasting, Lasting::Claude);
        let lasting = |tool, id| rules.lasting.allows(tool, id);
        for tool in [
            "Read",
            "Glob",
            "Grep",
            "Bash",
            "PowerShell",
            "WebFetch",
            "SandboxNetworkAccess",
            "mcp__calendar__list",
        ] {
            assert!(lasting(Some(tool), "allow-with-updates"), "{tool}");
        }
        for tool in [
            "Edit",
            "Write",
            "NotebookEdit",
            "WebSearch",
            "Agent",
            "Skill",
        ] {
            assert!(!lasting(Some(tool), "allow-with-updates"), "{tool}");
        }
        assert!(!lasting(None, "allow-with-updates"));
        assert!(lasting(Some("Skill"), "allow-skill-exact"));
        assert!(lasting(Some("Skill"), "allow-skill-prefix"));
        assert!(!lasting(Some("Bash"), "allow-skill-exact"));
        assert!(!lasting(Some("Bash"), "allow-always"));
        assert!(!lasting(Some("Bash"), "always"));
    }

    /// A provider whose options Fronde has not read gets nothing lasting and nothing on a mode
    /// switch, whatever ids it uses, Claude's included.
    #[test]
    fn an_unknown_provider_has_empty_allowlists() {
        let unknown = Provider::bare("gemini");
        assert_eq!(unknown.permissions, PermissionRules::NONE);
        assert!(unknown.permissions.mode_switch_options.is_empty());
        assert!(!unknown.permissions.switches_mode("exit-plan-default"));
        for (tool, id) in [
            (Some("Read"), "allow-with-updates"),
            (Some("mcp__fronde__memory_search"), "allow-with-updates"),
            (Some("Skill"), "allow-skill-exact"),
            (None, "allow-always"),
        ] {
            assert!(
                !unknown.permissions.lasting.allows(tool, id),
                "{tool:?} {id}"
            );
        }
        assert_eq!(unknown.session_meta.build(""), None);
        assert_eq!(unknown.mode_after_open, None);
        assert_eq!(unknown.sign_in_env, None);
        assert_eq!(unknown.install, Install::Directory);
        assert_eq!(unknown.usage, UsageSource::None);
        assert!(!unknown.background_turns);
    }

    #[test]
    fn providers_are_configured() {
        assert_eq!(Provider::named("claude"), Some(&Provider::CLAUDE));
        assert_eq!(Provider::named("codex"), Some(&Provider::CODEX));
        assert_eq!(Provider::named("agy"), Some(&Provider::AGY));
        assert_eq!(Provider::named("opencode"), Some(&Provider::OPENCODE));
        for id in ["gemini", "antigravity", "", "Claude", "Codex"] {
            assert_eq!(Provider::named(id), None, "{id}");
        }
    }

    /// OpenCode: the hub and the instructions in its configuration, its `build` mode, nothing
    /// lasting, no usage reading, a loopback server with a password.
    #[test]
    fn opencode_profile() {
        let opencode = &Provider::OPENCODE;
        assert_eq!(opencode.hub_header.value("FRONDE_HUB_TOKEN", ""), None);
        assert_eq!(opencode.session_meta.build(""), None);
        assert_eq!(opencode.mode_after_open, Some("build"));
        assert_eq!(opencode.sign_in_env, None);
        assert_eq!(opencode.permissions, PermissionRules::NONE);
        assert!(!opencode.permissions.lasting.allows(Some("bash"), "always"));
        assert_eq!(opencode.install, Install::NodeModules);
        assert_eq!(opencode.usage, UsageSource::None);
        assert!(opencode.background_turns);
        assert_eq!(
            opencode.server_password_env,
            Some("OPENCODE_SERVER_PASSWORD")
        );
        let files = opencode.home_files.unwrap();
        assert_eq!(
            files.instructions,
            Instructions::PromptFile(".fronde/instructions.md")
        );
        assert_eq!(files.skills, Skills::ThreadHome(".agents/skills"));
    }

    /// Codex: the hub in its own configuration, no `_meta`, its sandbox off, no sign-in
    /// variable, nothing lasting, usage from its app server.
    #[test]
    fn codex_profile() {
        let codex = &Provider::CODEX;
        assert_eq!(codex.hub_header.value("FRONDE_HUB_TOKEN", ""), None);
        assert_eq!(codex.session_meta.build(""), None);
        assert_eq!(codex.mode_after_open, Some("agent-full-access"));
        assert_eq!(codex.sign_in_env, None);
        assert_eq!(codex.permissions, PermissionRules::NONE);
        assert_eq!(codex.install, Install::NodeModules);
        assert_eq!(codex.usage, UsageSource::CodexAppServer);
        let files = codex.home_files.unwrap();
        assert_eq!(files.instructions, Instructions::SystemPrompt);
        assert_eq!(files.skills, Skills::ThreadHome(".agents/skills"));
        for name in ["OPENAI_API_KEY", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN"] {
            assert!(codex.sign_in_vars.contains(&name), "{name}");
        }
    }
}
