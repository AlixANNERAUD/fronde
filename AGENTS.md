# AGENTS.md

fronde (code name) is a personal agent hub written in Rust: it drives coding agents through their
own subscriptions over ACP, serves its memory and tools (a calendar component among them) over MCP,
and offers a web chat. One node serves one person. The architecture decisions are in
`docs/src/explanation/decisions/`.

## Layout

| Crate | Role |
| --- | --- |
| `crates/hub` (`fronde-hub`) | The tool registry and the MCP server (`tools.rs`, `mcp.rs`, `search.rs`, `guide.rs`), the tool sources and their supervisor (`source.rs`, `upstream.rs`), and the native tools (`memory/`, `user.rs`, `threads.rs`, `integrations.rs`, `services/`), including skill and memory proposals (`skills.rs`, `memory/proposal.rs`). `schedules/` holds the cron rules and the `schedules_*` tools. It also reads the configuration (`config.rs`, `private.rs` for secret files), opens the sources' stored secrets (`stored.rs`) and holds the rules for outgoing addresses (`origin.rs`). |
| `crates/fs` (`fronde-fs`) | Private files: 0700 directories, 0600 files and atomic replacement. |
| `crates/db` (`fronde-db`) | The one SQLite database `<data>/fronde.db` through SeaORM, with its key-value table, component approvals and data directory lock (`kv.rs`, `approvals.rs`, `running.rs`), the services, write leases and journal (`services.rs`), and paired browser devices (`browser_devices.rs`). It also keeps secrets in one store (`secret_store.rs`): by lifetime, in memory only (`ephemeral.rs`) or sealed in the database with a master key (`secrets.rs`, `master_key/`). It provides Linux process hardening (`hardening.rs`, `FRONDE_ALLOW_CORE_DUMPS`). |
| `crates/migration` (`fronde-migration`) | The schema migrations, one per change, applied when the database opens. |
| `crates/entity` (`fronde-entity`) | The SeaORM entities that `mise run entities` generates from the migrated schema. Never edit them by hand. |
| `crates/protocol` (`fronde-protocol`) | The types that the conversation log, the server and the web interface share: events and chat messages (`lib.rs`), request cards (`request.rs`) and usage windows (`usage.rs`). `text.rs` cleans text that comes from elsewhere. |
| `crates/requests` (`fronde-requests`) | Everything that waits on a person: the `requests` table, its answers, expiry and late answers (`lib.rs`, `late.rs`). `elicitation.rs` turns elicitation forms into cards, and `redact.rs` keeps the secrets Fronde holds out of every card. |
| `crates/agent` (`fronde-agent`) | The ACP client that drives the coding agent (`acp.rs`, `provider.rs`), one conversation's turns and cards (`assistant.rs`, `log.rs`, `permission.rs`, `elicitation.rs`), what the log keeps of replies, tool calls and thinking (`steps.rs`) without the secrets Fronde holds (`redact.rs`), and the threads with their sub-agents, wakes, agent pool and team policy (`threads.rs`, `threads/`). It keeps the files sent with messages and gives them to the agent (`attachments.rs`). It also reads subscription usage (`usage.rs`), signs in provider accounts (`sign_in.rs`) and confines agent processes, each with its own hub token (`confine.rs`, `scope.rs`, `tokens.rs`). |
| `crates/wasm` (`fronde-wasm`) | Runs tool components with wasmtime: host, manifest, approval and WIT version (`host.rs`, `manifest.rs`, `source.rs`, `api.rs`, `v0_1/`), and the HTTP gate (`egress.rs`, `dial.rs`). `python.rs` serves `code_run_python`. |
| `crates/component-sdk` (`fronde-component`) | The guest SDK that components depend on, with a copy of the WIT it targets. It stands alone: not in the root workspace, and with no dependency on another Fronde crate. |
| `wit/` | The components' WIT, one frozen directory per released version of `fronde:component`. |
| `components/` | The tool components, each a standalone Cargo project for `wasm32-wasip2` with its manifest `fronde-component.toml`: `echo` (the host's test bench) and `calendar` (CalDAV). |
| `crates/desktop` (`fronde-desktop`) | The Tauri application, which starts the node in its own process and also is its agents' `fronde` command (`app.rs`, ADR 0026). Tauri is behind the feature `app`: without it the crate is only first launch, autostart, notification texts and what the window may show (`navigation.rs`), which build and test with no system library. |
| `crates/mobile` (`fronde-mobile`) | The Android and iOS remote client. Only the local address chooser ships with the app. A node serves the React interface. Keep the node, adapters and Tauri IPC permissions out of the client. See [the build guide](docs/src/how-to/build-the-mobile-client.md). |
| `crates/server` (`fronde`) | The `fronde` binary and library serve `/mcp`, the service gateway (`gateway.rs`) and browser devices (`browser.rs`), handle sign-in, the chat WebSocket, uploads and the read-only viewer of the threads' working folders (`lib.rs`, `web.rs`, `ws.rs`, `attachments.rs`, `files.rs`, `files/`), provide the commands `serve`, `init`, `check`, `healthcheck`, `service`, `secret`, `account login`, `link`, `route` and `pair code`, run due schedules (`scheduler.rs`), start and stop a node inside a process (`node.rs`, which the command line in `cli.rs` and the desktop application use), install each thread's home files and the provider accounts' directories (`agent_home.rs`, `codex.rs`, `antigravity.rs`, `opencode.rs`), keep the node's links to a central or to other nodes (`link.rs`), and accept the links of other nodes (`peers.rs`), each opened on a browser origin of its own (`peers/origin.rs`). The settings page's routes (`settings.rs`) change `fronde.toml`'s accounts through `config_edit.rs`. This crate also provides what the hub needs from the process (`stdio.rs`, `thread_control.rs`, `integrations.rs`, `config_edit.rs`). The commands `search`, `ls`, `describe`, `run`, `ask`, `accounts`, `skill propose`, `memory propose`, `schedule`, `python-module`, `services`, `lease`, `journal` and `browser` are an MCP client of a running hub (`client.rs`), and `python-module` prints the Python module `fronde.py`. |
| `extension/` | The browser extension (TypeScript, Manifest V3, built with WXT from `wxt.config.ts` and `src/entrypoints/`), a standalone npm project with its own tests; `PROTOCOL.md` defines its WebSocket messages with the node. It depends on no Fronde crate. |
| `interface/` (not a crate) | The React and TypeScript web app that the node serves: sign-in, chat, threads and request cards (`src/pages/`, `src/components/`), with the tabbed side panel (`src/components/SidePanel.tsx`, one entry per viewer) and its file tab (`src/components/files/`, CodeMirror loaded lazily), its framework-free model (`src/model/`) and its types generated from `fronde-protocol` (`src/protocol/`). |
| `crates/link` (`fronde-link`) | What the central and a node that accepts links share: pairing codes and node tokens (`pairing.rs`), the connected nodes (`registry.rs`) and the relay of browser requests (`relay.rs`). |
| `crates/central` (`fronde-central`) | Signs people in, manages paired nodes in `central.db` and relays browser requests over each node's outbound WebSocket (`web.rs`, `nodes.rs`, `relay.rs`), on one origin for each node with `[server] node_domain` (`node_origins.rs`, `sessions.rs`). It uses shared process hardening from `fronde-db`, and the `central` modules of `fronde-migration` and `fronde-entity`. |

Components are built by `mise run components`, which builds each project listed in
`$FRONDE_COMPONENTS` and copies the `.wasm` files to `components/dist`, each with its manifest
beside it as `<name>.toml` (mr-boxington prunes idle target directories); the container image
ships them in `/app/components`; `fronde-wasm`'s tests load them from there, and `mise run test` builds them
first. Likewise `mise run python` fetches the Python runtime into `python/`, which the image ships in
`/app/python` and the tests load (`FRONDE_PYTHON_DIR` overrides it). `mise run build` builds them before the binary, which approves exactly those files. A component may not import `wasi:filesystem` or `wasi:sockets`. The SDK's `bindings` module
is the only place allowed `unsafe` code (the generated glue needs it); components forbid it.

The server serves the interface from `interface/dist` by default. Set `FRONDE_SITE_ROOT` to
use another directory. In development, `mise run interface-dev` serves the pages and proxies
`/ws` and `/auth` to `mise run dev` (`interface/vite.config.ts`). Keep backend routes for the
web interface under one of those prefixes.

## Commands

Everything goes through [mise](https://mise.jdx.dev), which pins the toolchain and routes Cargo
through mr-boxington.

| Command | Does |
| --- | --- |
| `mise install` | Installs the pinned tools |
| `mise run format` | Formats the code, components included |
| `mise run lint` | rustfmt check and clippy with `-D warnings`, on the Rust workspace, component SDK and components |
| `mise run components` | Release build of the components for wasm32-wasip2 into `components/dist` |
| `mise run python` | Fetches the pinned CPython WASI build (and tzdata) into `python/`, checks its hashes and byte-compiles the stdlib |
| `mise run test` | The test suite (nextest), after `components` and `python` |
| `mise run agent` | Installs the locked Claude and Codex ACP adapters and OpenCode (`agent/package-lock.json`) into `agent/node_modules`; Node.js comes from mise, which puts the adapters on `PATH` |
| `mise run agent-antigravity` | Installs the pinned Antigravity CLI and prints its path |
| `mise run deny` | cargo-deny: advisories, licences, bans, sources, for the root workspace and the components |
| `mise run check` | What CI runs: lint, tests, cargo-deny, `interface-test` |
| `mise run cross-check` | Checks the server packages for Windows GNU and Apple Silicon macOS from Linux |
| `mise run desktop-lint` | clippy on the desktop application with its window (needs WebKitGTK) |
| `mise run desktop-build` | The desktop application's `.deb` and AppImage into `target/release/bundle`, after `interface-build`, `components` and `python` |
| `mise run dev` | The server on http://127.0.0.1:8484 for `interface-dev` (password `fronde`; config and data in `target/dev`) |
| `mise run build` | Release build: `interface-build`, `components` and `python`, then `target/release/fronde` |
| `mise run interface-dev` | The React interface with hot reload on http://127.0.0.1:5173; `/ws` and `/auth` go to `mise run dev` |
| `mise run interface-build` | Release build of the React interface into `interface/dist`, with `.br` and `.gz` copies |
| `mise run interface-test` | Type check and Vitest tests of the React interface |
| `mise run interface-types` | Writes `interface/src/protocol/` (types and check vectors) from `fronde-protocol` |
| `mise run docs` | Builds the user guide (mdBook, `docs/`) into `docs/book` |
| `mise run extension-build` | Builds the browser extension into `extension/dist` (Chromium and Firefox) |
| `mise run extension-test` | Type check, unit tests and the headless Chromium test of the extension; not part of `test` or `check` |
| `npm run --prefix extension zip` | Packages the extension for both stores, with the sources archive, in `extension/dist` (after `extension-build`) |
| `mise run entities` | Regenerates `crates/entity` from the migrations with `sea-orm-cli` |

Builds are heavy: run one cargo command at a time, through `mise exec -- cargo …` or a mise task.

`crates/server/tests/live.rs` chats with the real Claude adapter on the owner's subscription. It
is ignored and runs only by hand, with `CLAUDE_CODE_OAUTH_TOKEN` set (the agent has a fresh home there) and `FRONDE_LIVE_AGENT` set to the adapter's path (`agent/node_modules/.bin/claude-agent-acp`, after `mise run agent`):
`mise exec -- cargo nextest run -p fronde --test live --run-ignored only --no-capture`.

## React interface

- `src/model/` contains the interface logic without React. Vitest tests this logic.
- `src/protocol/generated.ts` and `vectors.json` are written by `mise run interface-types`: never
  edit them by hand.
- npm versions are exact, with `package-lock.json`.

## Rules

- Keep it as simple as possible: add a mechanism only when its absence hurts.
- Integrations with outside services (a REST API, CalDAV, any standard) are components, not
  hub code; an upstream MCP server is used as it is when a good one exists. Native Rust is for
  the core: memory, scheduling, the hub itself. Every source of tools is a `ToolSource` under the
  supervisor, configured as a `[[sources]]` entry.
- Components are independent projects that will move to their own repositories: each has its own
  `Cargo.toml`, `Cargo.lock` and release profile, and depends only on `fronde-component` and
  external crates, never on another Fronde crate. The SDK depends on no Fronde crate either.
- A released WIT directory (`wit/v0.1`, …) is frozen: never edit it, not even to add a function or
  an enum case. A change is a new directory with its own host module (`crates/wasm/src/v0_2/`),
  and the host keeps serving the earlier versions.
- Tool names match `^[a-z][a-z0-9_]{0,63}$`; tool descriptions are short imperative rules; a tool
  error always says how to fix it. A component's tools start with a prefix of its manifest's
  `tool_prefixes`, which no other source uses.
- Durable structured state lives in the one database, `fronde.db`, through SeaORM; raw SQL only
  for FTS5. A schema change is a new migration, never an edit of a pushed one, followed by
  `mise run entities`: entities are generated, never edited by hand.
  Until the first release, breaking changes are allowed: no code to convert or read old data,
  old logs, old configuration or old messages between the node, the interface and the
  extension. A migration only changes the schema; it does not carry old rows over.
  The bundled SQLite is held at `libsqlite3-sys` 0.37 by sqlx-sqlite, so `deny.toml` ignores
  RUSTSEC-2026-0459: drop that ignore as soon as a sqlx release accepts 0.39.
  It also ignores the zbus 5 sub-crates flagged unmaintained (RUSTSEC-2026-0370 to 0372), which
  keyring-core's Secret Service store brings: oo7 0.7 is on zbus 6, but no keyring-core store uses
  it yet. Revisit by 2027-03.
- Secrets never appear in the configuration file, logs or tool output: `{ file = "…" }` or
  `{ env = "…" }` only, or `{ stored = "…" }` (sealed in `fronde.db`) for a component's
  credential, a URL upstream server's token, a command source's environment variable or a
  provider account's token.
- Resolved secrets are `secrecy` types. `expose_secret` is called only at the sites listed, with
  their count per file, in `crates/server/tests/secrets.rs` (`expose_secret_call_sites`); a new use
  is added to that list on purpose, and reviewed.
- Nothing read from an external source (web, email, document) is saved to memory automatically.
- Never lose calendar data the tools do not model: edits keep every component, property and
  parameter they do not change; only formatting (folding, parameter order, quoting, a text value's
  transfer encoding) may change. The calendar uses the owner's calcard fork, which keeps values
  as read: fix a loss there, not with a workaround in the component.
- Tests never touch a real calendar, model or MCP server: use `wiremock`, in-process fakes and
  temporary directories.
- Comments explain why, never restate the code. Docs are plain, concise English with no em dashes.
- The user guide in `docs/src` follows Diátaxis (tutorials, how-to guides, reference, explanation).
  A change to settings, endpoints, tools or behaviour updates the matching pages in the same commit.
- Work and push directly on `main`. Commits follow Conventional Commits (`feat:`, `fix:`, `test:`,
  `build:`, `ci:`, `docs:`, `chore:`), imperative, in English. Do not mention AI tools and add no
  `Co-Authored-By` or "Generated with" lines.
- Any change to text the driven agents read (the persona, the hub's MCP `instructions`, tool descriptions, refusals and hints returned to the agent, wake prompts) adds or extends an entry in `docs/src/reference/instruction-journal.md` in the same commit. Fill in the observed effect later, when it is known.
- Working notes (`docs/superpowers/`) stay local and are never committed.
