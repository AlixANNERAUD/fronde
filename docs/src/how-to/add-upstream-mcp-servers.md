# Add upstream MCP servers

Fronde can connect to other MCP servers and offer their tools to its agent and to every client of
`/mcp`. Add one `[[sources]]` entry with `kind = "mcp"` per server, with a unique `name` and
exactly one of `url` or `command`.

## A server over HTTP

```toml
[[sources]]
kind = "mcp"
name = "mcphub"
url = "https://mcphub.example/mcp"
token = { env = "MCPHUB_TOKEN" }
```

`token` is optional. Fronde sends it as `Authorization: Bearer <token>`. Like every secret, it
comes from a file, an environment variable or the encrypted store.
Use HTTPS for tokens. For a trusted local server, `local = true` also permits a token over HTTP.

For a server on this machine or the local network, add `local = true` to its entry.
Fronde checks the resolved addresses before it connects. Link-local and cloud metadata
addresses are always refused. Use the final URL if the server redirects to a different origin.

### Keep the token in the encrypted store

Store the token for the server's origin (scheme, host and port, no path), then name it:

```sh
fronde secret set mcphub --origin https://mcphub.example --config fronde.toml < mcphub-token
```

```toml
token = { stored = "mcphub" }
```

Fronde opens it each time it connects, and only for that origin: a secret stored for another
origin is refused, and the message gives the `fronde secret set` command to run. If the secret is
not stored yet, the server waits, with the same backoff as a server that is down, and connects
within a minute of `fronde secret set`, with no restart. `fronde check` says whether it opens,
never showing it. See
[Store a secret](store-a-secret.md).

## A server run as a command

```toml
[[sources]]
kind = "mcp"
name = "catalog"
command = ["/opt/catalog/bin/catalog-mcp"]
env = { CATALOG_TOKEN = { file = "catalog-token" } }
```

Install the program before you start Fronde. Fronde talks MCP over the command's standard input
and output. The command uses `<data>/sources/catalog/home` for its working directory and
`TMPDIR`. This is also the default for `HOME`.

The working directory is not Fronde's own. Give absolute paths in the arguments, for example
`command = ["python3", "/opt/catalog/server.py"]`, not `["python3", "server.py"]`.

To keep your own home instead, for example for tools that read their configuration from it,
pass it through `env`:

```toml
env = { HOME = { env = "HOME" } }
```

The command runs without a sandbox by default. To opt in on Linux, set `sandbox = true` in
the source entry. This limits access to files and sockets. When Landlock can restrict TCP
ports, the default destination port is 443. Use `connect_ports` to select the ports or set
it to `[]` to deny all outgoing TCP connections. Fronde refuses `connect_ports` without
`sandbox = true`.

Declare each secret in `env` with `{ file = "…" }`, `{ env = "…" }` or `{ stored = "…" }`.
Fronde resolves these values each time the command starts. Use the command below to bind a
stored secret to the source name.

```sh
fronde secret set catalog-token --origin stdio:catalog --config fronde.toml < catalog-token
```

Then set `env = { CATALOG_TOKEN = { stored = "catalog-token" } }`.
See [Command source confinement](../explanation/security.md#command-source-confinement) for the
platforms that can restrict the command's access.

## Names

`name` must match `^[a-z][a-z0-9_]{0,63}$`, must be unique among all sources, and may not be
`hub`, `browser`, `fronde` or `assistant` (a server's questions are headed with its name), or overlap the hub's reserved tool prefixes (`accounts_`, `browser_`, `code_`, `hub_`, `integrations_`, `memory_`, `schedules_`, `search_`, `services_`, `skill_`, `threads_`, `use_`, `user_`). Each
upstream tool becomes `<name>_<tool>`, lowercased, with any character outside `a-z`, `0-9` and `_`
turned into `_`, cut at 64 characters.

## How the agent finds them

Upstream tools are **deferred**: they do not appear in the tool list. The hub's instructions list
their names, not their schemas. The agent calls [`search_tools`](../reference/tools.md#tool-search)
with its need, checks the matching schemas, then calls `use_tool` with the chosen name. If two
servers expose similar tools, prefix the need with the server name, as in `work: list events`.
If `work` is unavailable, this search does not suggest tools from a different server.

## When a server asks you something

A server may ask you to fill a form while one of its tools runs (MCP's `elicitation/create`, or an
`input_required` round of MCP 2026-07-28). When the chat runs (`[web]`), Fronde tells servers it
takes forms, and shows each one as a card in the chat, headed with the server's name, such as
*Question de « github » (serveur MCP)*, saying whose call the server was serving (*Pendant un
appel de Fronde*) and, above *Envoyer*, that what you type goes to that server. The fields are those of the agent's forms (see
[Forms from the agent](../explanation/requests.md#forms-from-the-agent)): questions, texts,
numbers and toggles.

- *Refuser* sends the server a `decline`.
- A card left for **10 minutes** expires, and the server gets a `cancel`.
- The card closes, and the server gets a `cancel`, when the server gives up its own request, when
  the last call to the server ends (its caller gave it up, say), and, when Fronde's assistant
  alone was calling, when you press *Stop* or its turn ends.
- A form is shown only while a call to the server is in flight, one at a time per server: a form
  that comes outside a call, or while another of the server's cards is open, is cancelled
  unseen. `fronde serve` logs a warning for refused forms, at most once a minute per server.
- A pending card expires when Fronde restarts.

Fronde never takes a secret in a form. A form whose message or fields read like they ask for one
(*password*, *token*, *secret*…, or a field named *code*, *PIN* or *key*) is declined without a card, with a plain reason in
the answer's `_meta` (`fronde/refused`), and `fronde serve` logs which text tripped the rule. Give
such a server its secret through its configuration instead, such as its `token` above. A server's
forms by URL (a sign-in page) are cancelled: Fronde does not show them yet.

Without the chat, Fronde does not tell servers it takes forms, and cancels any form one sends
anyway.

## When a server is down

Fronde connects in the background and keeps trying, waiting 2 seconds at first and up to one
minute between attempts. A server that does not answer within 30 seconds counts as down. While it
is down, its tools answer that it is unreachable. When it comes back, its tools are listed again.
A stored token that is missing or stored for another origin is reported in the same way.
Check `fronde serve`'s log for `connected`, `disconnected` and `cannot start` lines.
