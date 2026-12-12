# How Fronde works

Fronde is one Rust binary, `fronde serve`, with two layers: a **hub** that owns your tools and
memory and serves them over MCP, and an **assistant** that drives one coding agent over ACP and
shows the conversation in a web chat.

```text
browser ──── /, /ws, /auth ───┐
                              ▼
                  ┌────── fronde serve ──────┐
                  │  web chat and its log    │
                  │  assistant ── ACP ───────┼──▶ claude-agent-acp ──▶ Claude
                  │                          │          │           (your subscription)
other agents ─────┼─▶ /mcp: the hub ◀── MCP ─┼──────────┘
                  │    memory, components,   │
                  │    tool registry ── MCP ─┼──▶ upstream MCP servers
                  └──────────────────────────┘
```

## The hub

The hub (`crates/hub`) is a registry of tools. Its own tools are written in Rust: memory and the
two tool-search tools. The others come from the `[[sources]]` of the configuration: tool
components, such as the calendar and reminders, and upstream MCP servers, whose tools are
prefixed with the server's name. The hub serves the registry at `/mcp` to any client with the
token.

One supervisor starts every source. A component that fails to load is skipped with a warning; an
upstream server that is down is retried, 2 seconds after the first failure and up to a minute
apart. While a source is down, its tools stay listed and answer that it is unreachable.

The hub is useful alone: without `[web]`, Fronde is only the hub, and agents you already use,
such as Claude Code in a terminal, get one shared memory and one calendar.

Tools from upstream servers are **deferred**: they stay out of the tool list, and an agent finds
them with `search_tools` and calls them with `use_tool`. A dozen servers would otherwise put
hundreds of tool schemas in the model's context on every turn.

## The assistant

With `[web]`, Fronde also runs an agent for its own chat (`crates/agent`). On the first message it
starts `claude-agent-acp`, the Claude Code ACP adapter, and opens a session with it over standard
input and output. The session gets the hub as an MCP server named `fronde`, reached over the
loopback with a token of its own, made when that agent process starts and kept only in memory,
and a short system prompt. The hub tells the agents' calls from those of outside clients, and one
thread's agent from another's, by that token alone: a call with an agent's token belongs to that
agent's thread and its running turn, a call with `server.token` to an outside client, named from
the `clientInfo` it gave. The token is revoked when Fronde lets the process go. The session id is
saved with its thread, so a restart resumes the same conversation.

Fronde does not start the adapter itself, but through a chain of programs that each `exec` the
next, so that the adapter keeps Fronde's pipes and process group:

```
fronde serve
  └─ systemd-run --user --scope --slice=fronde-agents.slice …   only with a systemd user manager
       └─ fronde __confine --policy '<json>' -- claude-agent-acp      always
            └─ claude-agent-acp, then Claude Code
```

`systemd-run` puts the agent in a scope capped by `[agent.limits]`; `fronde __confine` keeps
only the environment it needs, confines itself with Landlock and seccomp, and becomes the
adapter. See [Where the agent runs](security.md#where-the-agent-runs).

### Providers and models

What sets Claude apart from another agent speaking ACP is gathered in one **provider profile**
(`crates/agent/src/provider.rs`), data rather than code: the session's `_meta` (Claude Code's
tools, the allowed ones, no settings of the owner's, `AskUserQuestion`), the mode a session is
put in once open (`default`, since the adapter starts in `auto`), the variable its sign-in token
goes in (`CLAUDE_CODE_OAUTH_TOKEN`), how the session's MCP header carries the hub's token
(`Bearer ${FRONDE_HUB_TOKEN}`, which Claude Code expands from its environment), which permission
options a card may offer (the lasting ones Fronde knows and those allowed on a mode switch, see
[Permission cards](requests.md#permission-cards)), and what the sandbox grants for the program to
run (the adapter's `node_modules`), and where its agent says how much of the subscription is used
(Claude's: the rate limit in a `usage_update`'s `_meta`, see
[Usage and quotas](subscriptions.md#usage-and-quotas)), and where the thread's instructions and
skills go. Claude, Codex, Antigravity and OpenCode each have a profile. `[agent]` holds shared settings
and Claude's command. Codex's differs in each point: no `_meta`, the mode `agent-full-access`, no
sign-in variable (its sign-in is a file in the account's Codex home, made by device code), no MCP
server in the session (the account's `config.toml` declares the hub), no lasting permission
option, no usage reading, and the instructions sent as the session's system prompt. OpenCode,
through its own `opencode acp`, takes its settings from `OPENCODE_CONFIG_CONTENT`: the hub, the
model providers of its account and the instructions file in the thread's home. Its mode is
`build`, it has no lasting permission option and no usage reading, and it serves itself on a
loopback port that Fronde picks (see
[Connect an OpenCode account](../how-to/connect-an-opencode-account.md) and
[decision 0027](decisions/0027-opencode-provider.md)). Each thread
keeps its provider in its row. The threads you start use the first configured provider in this
order: Claude, Codex, Antigravity, OpenCode. The main conversation keeps its provider while that provider
has an account. Otherwise it moves to the default provider at the next start of Fronde, in a new
session. A sub-agent runs on its parent's provider or on the one `threads_start` names.
Antigravity runs only on turns you start. See [Why subscriptions and ACP](subscriptions.md#other-providers).

A thread may run on a chosen **model**, kept in its row; without one, the model its OpenCode
account names, else the agent's default. Fronde
chooses it through the session's config options, stable in ACP v1: the agent lists them when the
session opens or resumes, and the values of the option of category `model` are the models it
offers (the Claude adapter's option `model`). After each open or resume, Fronde sends
`session/set_config_option` with the thread's model, since a resumed session may come back on
the default. A model the agent does not list fails the start, and the log says which it lists;
an agent with no model option refuses any model. The models an agent listed are kept in the
key-value table (`provider/<id>`, `models`) for choosing one before an agent runs: a sub-agent's
model is chosen among them by `threads_start` (see [Threads and sub-agents](threads.md)). An
[owner message](../how-to/use-threads.md#choose-the-provider-and-the-model) can also request
a model. The node checks the choice against that provider's catalog and admits it with the
turn, not as a separate mutation. Before sending the prompt on a live or resumed session,
it checks that ACP reports the selected model as current. Only then does it save the choice
for later turns. Before switching from the agent's default, it records the current model
so a lost reply or a node restart after the change can safely restore it. A failed or
uncertain switch discards the agent connection, not the thread or the session history.

Each turn streams back as events: text, tool calls, permission requests, the end of the turn.
Fronde numbers them and saves each one in the database, committed to disk, before it broadcasts
it to every open page: a page never shows an entry a crash could lose. A page that reconnects
says which entry it saw last and gets only what it missed.

The usage readings a turn brings (`usage_update`s with a rate limit, and a prompt refused for a
limit) go to the **usage book** instead (`crates/agent/src/usage`): one per server, shared by
every agent process, it keeps the latest window of each kind per provider, a window replacing
another only when its reset is later, or the same and it came later, so that readings from
several processes end on the newest. A change is written to the key-value table
(`provider/<id>`, `usage`) by a task of the book's own, so that no write holds the agent's
messages, and loaded at start.

## Threads

Each conversation is a **thread**: a row of the `threads` table and a stream of its own in the
database, with its own agent session, whose id the row keeps. The chat is the main thread,
thread 1, over the topic `conversation`, the stream it had before threads existed. Fronde opens a
thread's conversation the first time it is needed, and at start any thread a stop left in the
middle of a turn, to close that turn. A request is shown in the stream of the thread it was asked
in. An archived thread refuses messages. The main thread is the chat's `/`, and is never
archived.

Each thread has its own agent process, started on the thread's first message, in its own
directories (`agent/` and `home/` for the main thread, `threads/<id>/work/` and
`threads/<id>/home/` for another), confined to them, in a systemd scope named after the thread,
and with its own hub token (see [Threads](security.md#threads)). Starting or stopping one never
stops another. A thread's agent can start threads of its own for a task, sub-agents, with the
`threads_*` tools: see [Threads and sub-agents](threads.md).

The chat's WebSocket carries every thread (see
[the chat WebSocket](../reference/endpoints.md#the-chat-websocket)). A socket streams one thread
at a time and switches with a new `hello` (one that names no thread streams the user's home,
and every server `hello` names that home); a page that names a thread, or asks for the list,
also gets the thread list, pushed again whenever a thread is made, renamed, organised or archived, a turn starts, waits or ends,
or a card opens or closes in it. Each thread's status is computed live: waiting for an agent,
running, or how its last turn ended, read from the thread's stream for a thread not open yet.
Every thread id a page sends is checked against the signed-in user, never trusted as an
identity: a thread that does not exist and one the user may not see are refused alike, and an
archived thread is read-only. The page lists the threads, a sub-agent's under its parent's, and
moves between them without loading again (see [Use several conversations](../how-to/use-threads.md)).

At most `[threads] max_running` agent processes run at once (3 by default), the main thread's
included: the **pool**. A turn whose thread has no agent running takes a slot before its agent
starts. When none is free, the pool stops the agent idle for the longest time (never one in a
turn); when every agent is in a turn, the message waits, and its thread says so once
(« En attente : d'autres conversations utilisent l'agent. »). It starts as soon as another turn
ends; Stop gives up the wait. Threads you did not start (the sub-agents an agent starts with
`threads_start`; an outside client's are planned) share all the slots but one and never stop the
agent of a thread you started, so a thread you talk to always gets one (with `max_running = 1`,
no slot is kept, and a sub-agent may stop your idle agent). A thread has at most
`[threads] children_running` (3) sub-agents in a turn at once (see
[Threads and sub-agents](threads.md#limits)). An agent idle
for `[threads] idle_stop` (10 minutes by default) stops, which frees its slot and revokes its
token; the next message starts it again and resumes its session. Under a systemd user manager,
`fronde-agents.slice` caps the memory of every agent together (`[agent.limits] total_memory`,
4 GiB by default), each scope still capping its own agent (2 GiB). Measured on Linux arm64 with
the adapter 0.107.0, signed out and confined: about 110 MiB for the adapter alone, through
`initialize`; about 290 to 450 MiB with the Claude Code process `session/new` starts, and about
300 MiB idle with that session. See [Configuration](../reference/configuration.md#threads).

## Requests

Anything that waits on a human is a **request**: a row in the `requests` table, shown as a card in
the conversation and answered once, from whichever signed-in page. The agent's permission requests
and forms (Claude's `AskUserQuestion`, as ACP elicitations) are cards of its running turn,
`user_ask` asks questions this way, and `user_secret` one secret, which goes to the secret store
and never to the agent. An upstream MCP server's form is a card too. A thread's question
or secret outlives the call that asked: answered after a restart or a cut call, it reaches that
thread's agent as a message. A tray above the message box and the tab's title count the open
cards. See [Requests and cards](requests.md).

## The web interface

The web interface in `interface/` is a React and TypeScript progressive web app
([decision 0018](decisions/0018-react-interface.md)). The server serves the built files from
`interface/dist` by default. Set `FRONDE_SITE_ROOT` to use another directory.

`interface/src/model/` handles chat events and reconnection. Its tests run without React.
`crates/protocol` generates the TypeScript message types from the server's message types.

## The central

`fronde-central` (`crates/central`) is a second binary for a household. It signs people in with
a name and a password, and it relays each person's browser to one of their nodes. A node opens
a WebSocket to the central and keeps it open. The binary messages of that WebSocket carry one
HTTP/2 connection, on which the central sends the browser's requests and the node answers with
its usual chat routes. With `[server] node_domain`, each node has its own browser origin,
`<node id>.<node_domain>`. The central runs no agent and stores no conversation. See
[Set up a central](../how-to/set-up-a-central.md) and
[ADR 0023](decisions/0023-fronde-central.md).

A node can also accept the links of other nodes of its owner, without a central, with the same
protocol. The crate `crates/link` holds what the central and such a node share. A node keeps
several links at once, and each link can have several addresses. See
[Pair two machines](../how-to/pair-two-machines.md) and
[ADR 0025](decisions/0025-node-pairing.md).

## Wasm components

`crates/wasm` runs WebAssembly components that bring tools, sandboxed and with a deny-by-default
HTTP gate. The gate's rules live in one place, `fronde_hub::origin`, shared by the configuration
and the sandbox: the `Origin` type (scheme, normalised host, port), parsed once when the
configuration loads and once per request, which addresses are local or never allowed, and which
origins may carry credentials. Integrations with outside services are components, the CalDAV calendar first: each is
a `.wasm` file with a manifest saying what it asks for, and a `[[sources]]` entry granting part
of it, approved by the files' hashes: those in the entry, or those of the components the binary
was built with (`crates/wasm/build.rs` hashes `components/dist`). See [Component interface](../reference/wit-interface.md)
and [Security model](security.md#wasm-components).

## The script world

`code_run_python` runs CPython built for WASI in the same wasmtime engine as components. It is a
profile of the host, not a WIT world: Python is a plain WASI preview 1 command, which reads a
JSON envelope (the code, the data, the time zone) on standard input and writes one JSON reply on
standard output, through a fixed runner that Fronde passes as its argument. No `fronde:component`
interface is involved, so the frozen WIT stays as it is. The script world has its own linker,
with WASI preview 1 and nothing else, and its own limits, larger than a component's because
CPython needs 40 MiB to start. It shares the engine, the epoch ticker that meters CPU, and the
mechanism of the call timeout with the tool world, not its values: a Python run has 30 s of wall
clock, waiting for a turn included, and a component call 60 s. Two runs go at once; others wait.

The `python.wasm` is compiled once, in memory, when the source starts; each call gets a fresh
instance, whose memory starts as a copy-on-write image of the compiled module. A call takes
around 140 ms on top of the code's own work (release build, 8 cores). CPython 3.16 moves to WASI 0.3 as a
component; moving to it means a component linker for this world, with no change to the tool. See
[Security model](security.md#python-sandbox).

## Planned

These are designed but **not built yet**:

- **More of the central.** The central starts one node process for each person on the server,
  sends push notifications for the nodes, and relays the browser extension.
