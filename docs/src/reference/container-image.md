# Container image

The `Dockerfile` at the root of the repository builds a node by default. See
[Run in Docker](../how-to/run-in-docker.md) to use it or [Central](#central) for the separate relay image.

## Contents

| Path | What |
| --- | --- |
| `/app/fronde` | The server. |
| `/app/site` | The built web interface (`FRONDE_SITE_ROOT`). |
| `/app/extension` | The signed browser extension packages that `extension/dist/signed` held at the build, if any (`FRONDE_EXTENSION_ROOT`). |
| `/app/components` | Tool components with their manifests: `calendar.wasm` and `calendar.toml`. A `[[sources]]` entry enables one; `/app/fronde` approves them without hashes in the entry, being built from the same files. |
| `/app/python` | CPython 3.15 for WASI (`python.wasm`) and its byte-compiled standard library (`lib/`), with the `tzdata` time zone database, for `code_run_python`. Licences: `LICENSE` (PSF License, CPython) and `LICENSE.tzdata` (Apache-2.0). Fronde refuses a `python.wasm` other than the build it pins. |
| `/opt/agent` | The Claude and Codex ACP adapters and OpenCode, installed from `agent/package-lock.json`. The adapters bring their own Claude Code and Codex CLI. |
| `/usr/local/bin/node` | Node.js 22, for the adapter. |

The image is based on Debian trixie-slim, with `ca-certificates`, `git` (to version the memory)
and `tini`.

## Settings

| Setting | Value |
| --- | --- |
| User | `65532:65532`, named `fronde` in `/etc/passwd`. Mounted secrets and a mounted `~/.claude` must be readable by this uid. With `docker run --user`, the new user must be in `/etc/passwd` too: else Fronde does not start with the sandbox on. |
| Entry point | `tini -- /app/fronde`. tini passes `docker stop`'s signal on to Fronde and reaps the agent's processes. |
| Command | `serve --config /config/fronde.toml` |
| Volume | `/data`, owned by 65532. Use it as `[data] dir`. |
| Port | `8484` |
| `HOME` | `/data/home`, so the agent's sign-in and settings survive restarts. |
| `PATH` | Starts with `/opt/agent/node_modules/.bin`, where `claude-agent-acp`, `codex-acp`, `codex` and `opencode` are. |
| Health check | `fronde healthcheck --config /config/fronde.toml` every 30 seconds, 6 second timeout, 20 second start period, 3 retries. |

## Mounts and variables to provide

| What | Where |
| --- | --- |
| Configuration | `/config/fronde.toml`, read-only. |
| Secrets | Any path, such as `/run/secrets/…`, named in the configuration. |
| Data | A volume on `/data`. |
| Claude sign-in | `CLAUDE_CODE_OAUTH_TOKEN`, or a Claude directory on `/data/home/.claude`. See [Sign Fronde in to Claude](../how-to/sign-in-to-claude.md). |
| Antigravity CLI | Mount a dedicated directory with the Linux `agy` executable for the container architecture. Add its container path to the agent's `PATH`. See [Connect an Antigravity account](../how-to/connect-an-antigravity-account.md). |

## Build

The builder stage installs mise at a pinned version, checked against its release checksums, then
the toolchain pinned in `mise.toml`, and runs `mise run build`, which builds the components
before the binary, so that the hashes of the shipped components it carries are those of the
files copied to `/app/components`. It also runs `mise run python`, which downloads the pinned
CPython WASI build and the tzdata wheel over https and checks them against their pinned sha256
before anything is unpacked. The build also builds the web interface with npm. Cargo's registry,
npm's downloads and the target directories, the components' included, are cache mounts, per
architecture. The image builds for `amd64` and `arm64`.

## Central

`docker build --target central -t fronde-central .` builds the relay instead of a node.
[Set up a central](../how-to/set-up-a-central.md#use-docker-compose) shows how to run it.
Use BuildKit so the build skips the node and adapter stages. It uses only the pinned host
Rust toolchain and builds `fronde-central` with `Cargo.lock`. The image contains neither
the node, Node.js, the adapters nor the Python and component runtimes.
It includes Debian's `ca-certificates` so the central can verify the HTTPS certificate of
an [OpenID Connect provider](../how-to/sign-in-with-oidc.md). OIDC is off by default.

The command is `tini -- /app/fronde-central serve --config /config/central.toml`, as
`65532:65532`. Mount the [configuration](central.md#configuration) read-only. Its own
`/data` volume holds `central.db`. The health check tests the TCP listener on port 8485,
which opens after the database. It needs no sign-in and still works with `node_domain`.
It does not check the reverse proxy or a node connection.
