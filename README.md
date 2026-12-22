<h1 align="center">Fronde</h1>

<p align="center">
  <strong>A personal assistant that runs on your own Claude subscription.</strong><br>
  A web chat with Claude, and your memory, calendar and tools served over MCP.
</p>

---

## Why “Fronde”

A *fronde* is a sling, the small one's weapon against giants, and *la Fronde* was the
17th-century French revolt against central power. Fronde runs at home as one binary and drives the
big models (Claude, Codex, Gemini) through your own subscriptions instead of locking you into their
platforms. It is pronounced the French way, /fʁɔ̃d/.

> One binary. Every agent. No masters.
>
> « La petite arme qui fait plier les géants. »

## What it is

Fronde is a small self-hosted server. It drives Claude Code through its
[ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp), signed in with your own
Claude subscription, and gives it one set of tools: a memory kept in Markdown files, your CalDAV
calendar and reminders, and the tools of other MCP servers. You talk to it from a web page on your
phone or computer. Other agents, such as Claude Code, Codex or T3 Code, reach the same tools at
`/mcp`.

## Features

- **Chat** from any browser, behind a password: answers stream in, the tools Fronde uses show as
  they run, any turn can be stopped, and the conversation survives restarts.
- **Your subscription**: Claude Code runs through its ACP adapter, with its shell, file, search,
  web, task list and skill tools allowed without a permission card. It delegates through Fronde's
  threads (`threads_start`), and calls Fronde's tools from its shell with the `fronde` client.
- **Memory** in plain Markdown files (`USER.md`, `MEMORY.md` and a dated journal), searchable and
  versioned with git.
- **Calendar and reminders** on any CalDAV server (Nextcloud, Radicale, Fastmail and others).
- **Python for calculations**: exact arithmetic, dates and aggregates in a sandboxed CPython for
  WASI, with the standard library only and no files or network.
- **More tools** from upstream MCP servers (MCPHub or any other), found with `search_tools`.
- **An MCP server** at `/mcp` behind a bearer token, for your other agents.
- **One binary or one container**, configured with one TOML file. Secrets live in files or
  environment variables, never in the configuration.

## Quick start

Native installs run as your own user, with no root. `fronde init` writes a minimal
`fronde.toml` and its two secrets (`fronde_token`, `fronde_password`, mode 0600) next to it. The
data goes to `$XDG_DATA_HOME/fronde` (`~/.local/share/fronde`). For [Docker](#docker), use
the separate Compose files for a node and an optional central.

For downloadable builds, see [native packages and checksums](docs/src/how-to/release.md).
macOS and Windows are experimental: agents there run without Linux confinement.

### Native, with mise

You need [mise](https://mise.jdx.dev) and Claude Code signed in to your
subscription (`claude` works in your terminal). Node.js comes from mise.

```sh
git clone https://github.com/AlixANNERAUD/fronde && cd fronde
mise install
mise run build
mise run agent
target/release/fronde init
target/release/fronde check --config fronde.toml
mise exec -- target/release/fronde serve --config fronde.toml
```

`fronde init` prints the chat password once; it is also in `fronde_password`. Open
http://127.0.0.1:8484 and sign in with it. `mise exec` puts the adapter installed by
`mise run agent` on the `PATH`; `init` also writes its path into the configuration when it runs
from the checkout. The server reads the chat's files
from `interface/dist`, where `mise run build` puts them; run it from the checkout, or set
`FRONDE_SITE_ROOT`.

### Docker

A **headless node** runs agents for one person and keeps conversations and attachments
in the `node-data` volume. Check the
[Linux host requirements](docs/src/how-to/run-in-docker.md#docker-compose).
On **first install**, run these commands from the checkout on the Docker host:

```sh
sudo sh deploy/node/init.sh
docker compose -f deploy/node/compose.yaml up --build --detach --wait
curl -fsS http://127.0.0.1:8484/health   # ok
```

Compose publishes HTTP on loopback only. Both services use secure cookies, so sign in
over HTTPS even on a private network:

- **Directly:** put an [HTTPS proxy](docs/src/how-to/reverse-proxy.md) in front of
  `127.0.0.1:8484`. Open the HTTPS address and enter the
  [node password](docs/src/how-to/run-in-docker.md#docker-compose).
- **Through a central:** [start the relay](docs/src/how-to/set-up-a-central.md#use-docker-compose)
  behind HTTPS on its host (`127.0.0.1:8485`), add a person and
  [link the node](docs/src/how-to/set-up-a-central.md#link-a-compose-node). The node opens
  the connection. The central keeps people and pairings in `central-data`, not conversations.

In *My connections*, [sign in to Codex](docs/src/how-to/connect-a-codex-account.md#2-sign-it-in)
on the preconfigured `chatgpt` account. To change providers, edit
`/etc/fronde/node/config/fronde.toml` on the host and
[recreate the node](docs/src/how-to/run-in-docker.md#docker-compose). Keep the configuration
read-only in the running container.

Already using [`docker run`](docs/src/how-to/run-in-docker.md#without-compose)? Keep its
`fronde-data` volume. The Compose example does not import it.

## Configuration

This example is for a node listening on loopback. For Compose, keep the settings from
the [node](deploy/node/fronde.example.toml) and [central](deploy/central/central.example.toml)
templates instead.

```toml
# Secrets are never written here: use { file = "…" } or { env = "…" }.

[server]
listen = "127.0.0.1:8484"
# Bearer token required on /mcp (at least 32 characters).
token = { file = "/run/secrets/fronde_token" }

[data]
dir = "/data"
timezone = "Europe/Paris"
user = "alix"

# The chat at /, behind a password. Without this section the server is only the MCP hub.
[web]
password = { file = "/run/secrets/fronde_password" }
# true when the page is served over https.
secure_cookie = false

# code_run_python: Python in a sandbox for calculations. The image ships the runtime here; from a
# checkout, `mise run python` fetches it into python/.
[python]
dir = "/app/python"

# The agent Fronde runs (ACP over stdio), started on the first message.
[agent]
command = ["claude-agent-acp"]
# Extra environment for the agent, written in plain text: never put a secret here.
env = {}
```

[`fronde.example.toml`](fronde.example.toml) also shows the memory caps and the `[[sources]]` of
tools: the calendar component and upstream MCP servers. `fronde check --config fronde.toml`
validates the file and its secrets, prints the hashes of each component and says which approval
applied.

### Migrating from `[calendar]` and `[[mcp]]`

Both sections are gone, and Fronde refuses them with a message saying what to write. An `[[mcp]]`
section becomes a `[[sources]]` entry with `kind = "mcp"` and the same keys. The calendar is now a
WebAssembly component, `calendar.wasm`, shipped in the image under `/app/components` (from a
checkout, `mise run build` builds it into `components/dist` first). For `[calendar]`, the message
is the entry to paste in its place, filled with your values:

```toml
[[sources]]
kind = "component"
name = "calendar"
path = "/app/components/calendar.wasm"
allow = ["https://cloud.example"]   # the origin of the two URLs

[sources.settings]
events_url = "https://cloud.example/remote.php/dav/calendars/alix/personal/"
reminders_url = "https://cloud.example/remote.php/dav/calendars/alix/tasks/"

[[sources.credentials]]
origin = "https://cloud.example"
basic = { username = "alix", password = { env = "FRONDE_CALDAV_PASSWORD" } }
```

The calendar shipped with Fronde needs no hashes: the binary knows those of the components built
with it, and `fronde check` says "approved: shipped with this build". A component from elsewhere
needs the `sha256` and `manifest_sha256` that `fronde check` prints. The component never sees the
password: Fronde adds it to requests for that origin, over https only (or plain http to
`localhost`; in Docker, that is the container). See the "Configure the calendar" guide in
`docs/`.

## Signing Fronde in to Claude

Fronde gives each Claude Code process its own home and a limited environment.

- **Native**: use a token as described in the [sign-in guide](docs/src/how-to/sign-in-to-claude.md).
  To run your installed Claude Code instead of the one bundled with the adapter, set
  `env = { CLAUDE_CODE_EXECUTABLE = "/home/you/.local/bin/claude" }` under `[agent]`.
- **Docker:** with `docker run`, follow the
  [Claude token guide](docs/src/how-to/sign-in-to-claude.md#docker-with-a-token-recommended).
  The Compose example configures Codex instead. Never put a token in `fronde.toml`.

When the agent is not signed in, the chat answers « L'agent n'est pas connecté à Claude » and the
server's log has the details. When the adapter is missing, it asks to install it.

## Behind a reverse proxy

This example serves a node directly. For a central, use the
[central proxy settings](docs/src/how-to/set-up-a-central.md#2-serve-it-over-https).

- Forward the `Host` header unchanged. The chat's WebSocket (`/ws`) only opens when the page's
  `Origin` matches the `Host` the server receives.
- Pass WebSocket upgrades through on `/ws`.
- Serve it over https and set `secure_cookie = true` under `[web]`.

Caddy does all of this with `reverse_proxy 127.0.0.1:8484`. With nginx:

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    # listen, server_name and certificates as usual
    location / {
        proxy_pass http://127.0.0.1:8484;
        proxy_http_version 1.1;
        proxy_set_header Host $http_host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_read_timeout 1h;
    }
}
```

## Using the tools from other agents

Any MCP client reaches Fronde's tools at `/mcp` with the header
`Authorization: Bearer <token>`. For Claude Code:

```sh
claude mcp add --transport http fronde http://127.0.0.1:8484/mcp \
  --header "Authorization: Bearer $(cat fronde_token)"
```

## Development

You need [mise](https://mise.jdx.dev).

```sh
mise install
mise run check   # what CI runs: rustfmt, clippy, tests, cargo-deny
mise run build   # target/release/fronde and the web interface
```

The web interface is a React and TypeScript app in `interface/`. Vite builds it into static files
that the server serves. To work on it, run the server and the interface side by side:

```sh
mise run dev             # the server on http://127.0.0.1:8484, password `fronde`
mise run interface-dev   # the interface with hot reload on http://127.0.0.1:5173
```

Open http://127.0.0.1:5173. Vite serves the pages and passes the chat's WebSocket (`/ws`) and the
sign-in forms (`/auth/…`) to the server. `mise run dev` keeps its configuration and data in
`target/dev`, and needs the Claude adapter on the `PATH` to chat. `mise run interface-build`
builds the interface alone, into `interface/dist`.

See [`AGENTS.md`](AGENTS.md) for the layout and the rules.

## Documentation

The user guide is an mdBook in [`docs/`](docs/src/SUMMARY.md): a tutorial, how-to guides, the
reference and explanations. `mise run docs` builds it into `docs/book`.

---

Developed by [Alix ANNERAUD](https://alix.anneraud.fr).
The [project page](https://alix.anneraud.fr/projects/fronde) explains the design choices.
