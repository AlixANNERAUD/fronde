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
| `crates/db` (`fronde-db`) | The one SQLite database `<data>/fronde.db` through SeaORM, with its key-value table, component approvals and data directory lock (`kv.rs`, `approvals.rs`, `running.rs`), the services, write leases and journal (`services.rs`), and paired browser devices (`browser_devices.rs`). It also keeps secrets, sealed in the database with a master key (`secrets.rs`, `master_key/`) or in memory only (`ephemeral.rs`), and provides Linux process hardening (`hardening.rs`, `FRONDE_ALLOW_CORE_DUMPS`). |
| `crates/migration` (`fronde-migration`) | The schema migrations, one per change, applied when the database opens. |
| `crates/entity` (`fronde-entity`) | The SeaORM entities that `mise run entities` generates from the migrated schema. Never edit them by hand. |
| `crates/protocol` (`fronde-protocol`) | The types that the conversation log, the server and the web interface share: events and chat messages (`lib.rs`), request cards (`request.rs`) and usage windows (`usage.rs`). `text.rs` cleans text that comes from elsewhere. |
| `crates/requests` (`fronde-requests`) | Everything that waits on a person: the `requests` table, its answers, expiry and late answers (`lib.rs`, `late.rs`). `elicitation.rs` turns elicitation forms into cards. |
| `crates/agent` (`fronde-agent`) | The ACP client that drives the coding agent (`acp.rs`, `provider.rs`), one conversation's turns and cards (`assistant.rs`, `log.rs`, `permission.rs`, `elicitation.rs`), and the threads with their sub-agents, wakes, agent pool and team policy (`threads.rs`, `threads/`). It also reads subscription usage (`usage.rs`), signs in provider accounts (`sign_in.rs`) and confines agent processes, each with its own hub token (`confine.rs`, `scope.rs`, `tokens.rs`). |
| `crates/client` (`fronde-client`) | The web interface's logic without a framework, tested natively: chat, thread list, tray, usage meter and reconnection (`chat.rs`, `threads.rs`, `tray.rs`, `usage.rs`, `connection.rs`). |
| `crates/web` (`fronde-web`) | The Dioxus single-page interface: sign-in and chat (`pages/`), request cards, thread list and usage meter (`components/`), and the WebSocket (`socket.rs`). |
| `crates/wasm` (`fronde-wasm`) | Runs tool components with wasmtime: host, manifest, approval and WIT version (`host.rs`, `manifest.rs`, `source.rs`, `api.rs`, `v0_1/`), and the HTTP gate (`egress.rs`, `dial.rs`). `python.rs` serves `code_run_python`. |
| `crates/component-sdk` (`fronde-component`) | The guest SDK that components depend on, with a copy of the WIT it targets. It stands alone: not in the root workspace, and with no dependency on another Fronde crate. |
| `wit/` | The components' WIT, one frozen directory per released version of `fronde:component`. |
| `components/` | The tool components, each a standalone Cargo project for `wasm32-wasip2` with its manifest `fronde-component.toml`: `echo` (the host's test bench) and `calendar` (CalDAV). |
| `crates/server` (`fronde`) | The `fronde` binary and library serve `/mcp`, the service gateway (`gateway.rs`) and browser devices (`browser.rs`), handle sign-in, the chat WebSocket and reports (`lib.rs`, `web.rs`, `ws.rs`, `reports.rs`), provide the commands `serve`, `init`, `check`, `healthcheck`, `service`, `secret`, `account login` and `link`, run due schedules (`scheduler.rs`), and install each thread's home files and the provider accounts' directories (`agent_home.rs`, `codex.rs`, `antigravity.rs`), and keep the node's link to a central (`central.rs`). This crate also provides what the hub needs from the process (`stdio.rs`, `thread_control.rs`, `integrations.rs`, `config_edit.rs`). The commands `search`, `ls`, `describe`, `run`, `ask`, `accounts`, `report`, `skill propose`, `memory propose`, `schedule`, `python-module`, `services`, `lease`, `journal` and `browser` are an MCP client of a running hub (`client.rs`), and `python-module` prints the Python module `fronde.py`. |
| `extension/` | The browser extension (TypeScript, Manifest V3), a standalone npm project with its own tests; `PROTOCOL.md` defines its WebSocket messages with the node. It depends on no Fronde crate. |
| `interface/` (not a crate) | The React and TypeScript web app that the node serves: sign-in, chat, threads and request cards (`src/pages/`, `src/components/`), with its framework-free model (`src/model/`) and its types generated from `fronde-protocol` (`src/protocol/`). |
| `crates/central` (`fronde-central`) | Signs people in, manages paired nodes in `central.db` and relays browser requests over each node's outbound WebSocket (`web.rs`, `links.rs`, `relay.rs`). It uses shared process hardening from `fronde-db`, and the `central` modules of `fronde-migration` and `fronde-entity`. |

Components are built by `mise run components`, which builds each project listed in
`$FRONDE_COMPONENTS` and copies the `.wasm` files to `components/dist`, each with its manifest
beside it as `<name>.toml` (mr-boxington prunes idle target directories); the container image
ships them in `/app/components`; `fronde-wasm`'s tests load them from there, and `mise run test` builds them
first. Likewise `mise run python` fetches the Python runtime into `python/`, which the image ships in
`/app/python` and the tests load (`FRONDE_PYTHON_DIR` overrides it). `mise run build` builds them before the binary, which approves exactly those files. A component may not import `wasi:filesystem` or `wasi:sockets`. The SDK's `bindings` module
is the only place allowed `unsafe` code (the generated glue needs it); components forbid it.

The server has no dependency on an interface: it serves the built one as static files from
`FRONDE_SITE_ROOT` (default `interface/dist`, written by `mise run interface-build`). In
development, `mise run interface-dev` serves the pages itself and proxies `/ws` and `/auth` to
`mise run dev` (`interface/vite.config.ts`). Keep backend routes for the web interface under one
of those prefixes. The command-line client and service gateway use the node address.

Server-side Cargo commands leave out `fronde-web` (`$FRONDE_SERVER_PACKAGES`), whose
dependencies are wasm-only. Lint and tests run it on its own, natively and for wasm32. It embeds
`crates/web/assets/tailwind.css` at compile time: the hidden `web-css` task generates it from
`crates/web/style/tailwind.css` with mise's Tailwind, and `lint`, `test`, `web-build` and
`web-dev` run it first.

## Commands

Everything goes through [mise](https://mise.jdx.dev), which pins the toolchain and routes Cargo
through mr-boxington.

| Command | Does |
| --- | --- |
| `mise install` | Installs the pinned tools |
| `mise run format` | Formats the code, components included |
| `mise run lint` | rustfmt check and clippy with `-D warnings`, on the server code, the web interface (native and wasm32) and the components (wasm32-wasip2) |
| `mise run components` | Release build of the components for wasm32-wasip2 into `components/dist` |
| `mise run python` | Fetches the pinned CPython WASI build (and tzdata) into `python/`, checks its hashes and byte-compiles the stdlib |
| `mise run test` | The test suite (nextest), after `components` and `python` |
| `mise run agent` | Installs the locked Claude and Codex ACP adapters (`agent/package-lock.json`) into `agent/node_modules`; Node.js comes from mise, which puts the adapters on `PATH` |
| `mise run agent-antigravity` | Installs the pinned Antigravity CLI and prints its path |
| `mise run deny` | cargo-deny: advisories, licences, bans, sources, for the root workspace and the components |
| `mise run check` | What CI runs: lint, tests, cargo-deny, `interface-test` |
| `mise run cross-check` | Checks the server packages for Windows GNU and Apple Silicon macOS from Linux |
| `mise run dev` | The server on http://127.0.0.1:8484 for `interface-dev` (password `fronde`; config and data in `target/dev`) |
| `mise run web-dev` | The Dioxus interface with hot reload on http://127.0.0.1:8080 (dx serve); `/ws` and `/auth` go to `mise run dev` |
| `mise run web-build` | Release build of the Dioxus interface into `target/dx/fronde-web/release/web/public` |
| `mise run build` | Release build: `interface-build`, `components` and `python`, then `target/release/fronde` |
| `mise run interface-dev` | The React interface with hot reload on http://127.0.0.1:5173; `/ws` and `/auth` go to `mise run dev` |
| `mise run interface-build` | Release build of the React interface into `interface/dist`, with `.br` and `.gz` copies |
| `mise run interface-test` | Type check and Vitest tests of the React interface |
| `mise run interface-types` | Writes `interface/src/protocol/` (types and check vectors) from `fronde-protocol` |
| `mise run docs` | Builds the user guide (mdBook, `docs/`) into `docs/book` |
| `mise run extension-build` | Builds the browser extension into `extension/dist` (Chromium and Firefox) |
| `mise run extension-test` | Type check, unit tests and the headless Chromium test of the extension; not part of `test` or `check` |
| `mise run entities` | Regenerates `crates/entity` from the migrations with `sea-orm-cli` |

Builds are heavy: run one cargo command at a time, through `mise exec -- cargo …` or a mise task.

`crates/server/tests/live.rs` chats with the real Claude adapter on the owner's subscription. It
is ignored and runs only by hand, with `CLAUDE_CODE_OAUTH_TOKEN` set (the agent has a fresh home there) and `FRONDE_LIVE_AGENT` set to the adapter's path (`agent/node_modules/.bin/claude-agent-acp`, after `mise run agent`):
`mise exec -- cargo nextest run -p fronde --test live --run-ignored only --no-capture`.

## Dioxus 0.7 usage

Pinned in `Cargo.toml`; `crates/web` is the app, `crates/client` its framework-free model.

- `rsx!` with `#[component]` functions; lists use `for` with a stable `key` (generation and seq,
  never the row version, which would remount the node on each chunk).
- Shared state is `Signal`s; the WebSocket lives in one `use_coroutine` (`socket.rs`) that owns the
  socket and the retry timer. Connection logic stays in `fronde-client`, native and tested.
- Components and pages take plain props (no context needed to render) so `dioxus-ssr` and
  VirtualDom tests drive them natively.
- Browser-only code (sockets, timers, `web_sys`) sits behind `cfg(target_arch = "wasm32")`, with a
  native stub for tests.
- Vendored rust-ui components keep upstream classes; changes carry a `// fronde:` marker.
- Tailwind is built by `mise run web-css`, not by `dx`; `dx` only bundles the wasm.
- Dev: `mise run web-dev` for the UI (proxies `/ws` and `/auth` to the backend), plus `mise run dev` for the backend
  in another terminal. Release: `mise run web-build`.

## React interface

`interface/` replaces the Dioxus interface, which stays until its removal. A fix of an existing
behaviour goes to both; a new feature goes to `interface/` only.

- `src/model/` is the port of `crates/client` and `src/protocol/check.ts` of
  `fronde_protocol::request::check`: no React, tested with Vitest.
- `src/protocol/generated.ts` and `vectors.json` are written by `mise run interface-types`: never
  edit them by hand.
- npm versions are exact, with `package-lock.json`.
- The node serves `interface/dist` by default.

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
- Rust/UI components are vendored by hand in `crates/web/src/components/ui/`, with
  `crates/web/src/components/LICENSE-rust-ui` (MIT) beside them: keep their classes and
  structure, and mark any change to them in place with a `// fronde:` comment. Icons are Lucide's
  (ISC, `crates/web/src/components/LICENSE-lucide`), drawn inline in
  `crates/web/src/components/icons.rs`; add one there from Lucide's paths rather than adding an
  icon crate.
- Comments explain why, never restate the code. Docs are plain, concise English with no em dashes.
- The user guide in `docs/src` follows Diátaxis (tutorials, how-to guides, reference, explanation).
  A change to settings, endpoints, tools or behaviour updates the matching pages in the same commit.
- Work and push directly on `main`. Commits follow Conventional Commits (`feat:`, `fix:`, `test:`,
  `build:`, `ci:`, `docs:`, `chore:`), imperative, in English. Do not mention AI tools and add no
  `Co-Authored-By` or "Generated with" lines.
- Any change to text the driven agents read (the persona, the hub's MCP `instructions`, tool descriptions, refusals and hints returned to the agent, wake prompts) adds or extends an entry in `docs/src/reference/instruction-journal.md` in the same commit. Fill in the observed effect later, when it is known.
- Working notes (`docs/superpowers/`) stay local and are never committed.
