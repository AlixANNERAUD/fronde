# Configuration

Fronde reads one TOML file, given with `--config`. Unknown sections and keys are errors, so a typo
never goes unnoticed. The file is read at start: restart Fronde after a change.
`fronde check --config <file>` validates it and its secrets. The repository's
[`fronde.example.toml`](https://github.com/AlixANNERAUD/fronde/blob/main/fronde.example.toml)
shows every section.

## Relative paths

A relative path in the file (`[data] dir`, a secret `file`, a component's `path`, `[python] dir`,
`[secrets] master_key`, `[browser] firefox_package`) is resolved from the directory
containing the configuration file, whatever directory Fronde is started from, and becomes
absolute. Earlier versions read relative secret paths from the working directory.

## Secrets

A secret is never written in the file. It is one of:

| Form | Meaning |
| --- | --- |
| `{ file = "/run/secrets/name" }` | The file's content, without its trailing line breaks. A relative path is read from the directory of the configuration file, not from Fronde's working directory. |
| `{ env = "NAME" }` | The value of the environment variable `NAME`. |
| `{ stored = "name" }` | The secret stored under `name`, encrypted in `fronde.db`. `fronde secret set` stores it, bound to the origin or command source named there; see [Store a secret](../how-to/store-a-secret.md). `fronde link` stores the token of a link, bound to the link. |

The settings below marked *secret* take one of these forms, except `{ stored = "…" }`, which only
a component's credential, an upstream server's `token` or `env` values, an account's
`oauth_token`, `[links.<name>] token` and `[central] token` accept. Use `{ file = "…" }` or
`{ env = "…" }` for `server.token` and `[web] password`.

When secrets are stored, Fronde checks the master key as it starts: a key that is not the one
that sealed them, no key at all, or a keychain that is locked or out of reach, stops it with an
error that says what to do. `fronde check` does the same. Where the key is kept is set in
[`[secrets]`](#secrets-1).

A secret file must be private. On Unix, Fronde refuses a file that group or others can read or
write, or that another user owns, and says so: `secret file <path> is readable by other users; run
chmod 600 <path>`. `fronde check` reports it too. For Docker secrets, which are usually mode 0444
and owned by root, set the environment variable `FRONDE_ALLOW_SHARED_SECRET_FILES=1` to skip
this check. It is off by default and applies to every secret file.

`fronde serve` keeps secrets out of core dumps and away from other processes of the same user on
Linux. Set `FRONDE_ALLOW_CORE_DUMPS=1` to turn that off while debugging a crash; see
[Security model](../explanation/security.md#core-dumps-and-other-processes).

## `[server]`

Required.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `listen` | address | `"127.0.0.1:8484"` | Address and port to listen on. Use `"0.0.0.0:8484"` in a container. With the chat enabled and a specific non-loopback address, Fronde also listens on loopback on the same port for thread tool calls. |
| `token` | secret | required | Bearer token for `/mcp`. At least 32 characters. Fronde's own agent uses it too. The chat's sign-in cookie is made with a key derived from it: changing it signs every browser out. |

## `[data]`

Required.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | `$XDG_DATA_HOME/fronde`, else `~/.local/share/fronde` (macOS and Windows: the platform's per-user data directory) | Where Fronde keeps its memory, index and conversation. Created (mode 0700) if missing; it must be writable by the user running Fronde. A relative path is read from the configuration file's directory. See [Data directory](data-directory.md). |
| `timezone` | IANA name | required | Time zone of the journal, the calendar and reminders, such as `"Europe/Paris"`. |
| `user` | string | `"me"` | Your name: what the assistant calls you, in its instructions and its system prompt, and on a card you answered. |

## `[secrets]`

Optional.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `backend` | `"auto"`, `"systemd"`, `"keychain"` or `"file"` | `"auto"` | Where the master key of the [stored secrets](../how-to/store-a-secret.md) is kept. See below. |
| `master_key` | `{ file = "…" }` | `master.key` beside the configuration file | The key file of the `file` backend, created (mode 0600) with the first secret. A relative path is read from the configuration file's directory. Only `{ file = "…" }`: the key never comes from an environment variable, which the processes Fronde starts, such as an upstream MCP server's command, inherit. |

The backends:

- `systemd`: the credential `fronde-master-key`, which systemd decrypts into
  `$CREDENTIALS_DIRECTORY` for a unit that has `LoadCredentialEncrypted=fronde-master-key:…`.
  Fronde only reads it: create it with `systemd-creds encrypt` (see
  [Run as a systemd service](../how-to/run-as-a-service.md#keep-the-master-key-in-a-systemd-credential)).
- `keychain`: the platform's keychain (Secret Service on Linux, such as GNOME Keyring or KWallet;
  the Keychain on macOS; the Credential Manager on Windows), entry `fronde` /
  `master-key@<hash of the data directory>`, one per data directory. Fronde makes the key there
  with the first secret, and the database records the entry's name, so that a data directory
  moved elsewhere keeps using it. Each call has 2 seconds to answer, and one runs at a time.
- `file`: the file `master_key` names.

With `auto`, the first secret stored makes or finds the key in the first of these that can hold
it: the systemd credential if the service has one, else the keychain, else, when there is no
keychain or it cannot be reached, the file. A keychain that is there but locked, or that does not
answer within 2 seconds (an unlock prompt), stops the first secret with an error that says to
unlock it and try again, rather than putting the key in a file. The database then records that
backend, and `auto` uses it alone from then on, even after the last secret is removed. A keychain
that is locked when Fronde starts, as after a reboot before the desktop session unlocks it, stops
Fronde with an error that says to unlock it: Fronde never makes a key in another place while
secrets are stored, since that key could not open them. A database from a version without
backends keeps its key file.

A backend named here is used alone, even when the database records another: a key moved there by
hand opens the stored secrets, and the record then follows it. If the key is not there, or does
not open them, the error names the recorded backend and says to set `backend = "auto"` or that
backend.

The key file is kept out of the data directory, so that a backup of the data directory, or a
snapshot of its volume, does not hold it with the secrets it opens (see
[Data directory](data-directory.md)). Pick a file outside `[data] dir`. Fronde must be able to
create it in its directory when the first secret is stored: if the configuration's directory is
read-only, as in a container where it is mounted read-only, set `master_key` to a file in a
writable directory of its own (see [Run in Docker](../how-to/run-in-docker.md)). A key left in
the data directory by an earlier version is moved to this file at the next start or
`fronde secret` command; if both hold a key and they differ, Fronde refuses to start.
To move the key from one backend to another, use `fronde secret move-key` (see
[Store a secret](../how-to/store-a-secret.md#move-the-master-key)): set `backend` to `"auto"`
or to the new backend first.

With the environment variable `FRONDE_KEYCHAIN=off`, Fronde behaves as if the machine had no
keychain: `auto` keeps a first key in the file, and `backend = "keychain"` fails with an error
that names the variable. Fronde warns at start while it is set. The repository's `mise.toml` and
`.cargo/config.toml` set it, so that tests and `mise run dev` never reach the keychain of the
machine they run on. A Fronde started by systemd or Docker does not get it.

## `[memory]`

Optional.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `memory_limit` | integer | `4000` | Maximum size of `MEMORY.md`, in characters. |
| `user_limit` | integer | `2000` | Maximum size of `USER.md`, in characters. |
| `git` | boolean | `true` | Commit the memory directory with git after each change. Needs `git` on the `PATH`. |

## `[[sources]]`

Zero or more sources of tools besides Fronde's own (memory and tool search), each an upstream
MCP server or a tool component. `kind` says which. Every source has a `name`, unique among all
sources, matching `^[a-z][a-z0-9_]{0,63}$`, and not `hub`, which is reserved for Fronde's own
tools, nor `python`, `[python]`'s, with `[python]` or without. The name `browser` is reserved for
browser tools. An existing source with the name `browser` stops startup. Change its
`[[sources]].name` and update callers to use the new source prefix. If the source uses stored
credentials, store them again for the new source name.

Earlier versions had `[calendar]` and `[[mcp]]`: Fronde now refuses them and says what to write
instead. The calendar is a component (see
[Configure the calendar](../how-to/configure-calendar.md)); an `[[mcp]]` section becomes a
`[[sources]]` entry with `kind = "mcp"` and the same keys.

### `kind = "mcp"`

An upstream MCP server. See [Add upstream MCP servers](../how-to/add-upstream-mcp-servers.md).

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Required. Prefixes the server's tools, so it cannot overlap the hub's reserved prefixes (`accounts_`, `browser_`, `code_`, `hub_`, `integrations_`, `memory_`, `schedules_`, `search_`, `services_`, `skill_`, `threads_`, `use_`, `user_`). |
| `url` | URL | Streamable HTTP address of the server. |
| `local` | boolean | With `url` only. Set to `true` to allow addresses on this machine or its local networks. The default is `false`. Fronde always refuses link-local and cloud metadata addresses from its own lookup. |
| `command` | array of strings | Installed program and arguments. Fronde talks MCP over standard input and output. The command runs in its private home, `<data>/sources/<name>/home`: give paths in arguments as absolute paths. Arguments that set a Claude sign-in variable are refused. |
| `env` | table of secrets | With `command` only. Sets variables each time the command starts, including an optional override for `HOME`. `PATH`, `TMPDIR` and Claude's sign-in variables are reserved. Codex's (`OPENAI_*`, `CODEX_*`, `MODEL_PROVIDER`) are allowed: a Codex account signs in with a file, never a variable, and a server may use them for its own API. Store a secret for `stdio:<name>` to use `{ stored = "…" }`. |
| `sandbox` | boolean | With `command` only. Set to `true` to opt in to Landlock and seccomp on Linux. Defaults to `false`. Fronde warns and starts the command if confinement is unavailable. |
| `connect_ports` | array of port numbers | Requires `sandbox = true`, and applies on Linux with Landlock TCP rules. Sets the allowed TCP destination ports. The default is `[443]`. An empty list denies all TCP connections. |
| `token` | secret | Optional, with `url` only: sent as `Authorization: Bearer <token>`. Never `{ env = "…" }` naming a Claude sign-in variable. `{ stored = "name" }` is opened for the URL's origin each time Fronde connects: a name not stored yet, or stored for another origin, is waited for and tried again with backoff. |

Each server sets exactly one of `url` or `command`.

Fronde resolves the URL's host once per session and checks the addresses. Direct connections
use those addresses. If the system proxy handles the request, the proxy may also resolve the
host. Fronde still resolves it first: on a network where only the proxy resolves names, the
source fails to start with `cannot resolve`. Fronde follows only HTTP 307 and 308 redirects
within the same origin. Use HTTPS for a token unless you set `local = true`. `fronde check`
warns when a URL names a local host without that setting.

```toml
[[sources]]
kind = "mcp"
name = "mcphub"
url = "https://mcphub.example/mcp"
token = { env = "MCPHUB_TOKEN" }
```

### `kind = "component"`

A tool component: a WebAssembly file run in a sandbox, with no files and no network except the
origins granted here. Its manifest says what it asks for (see
[Component manifest](component-manifest.md)); this entry grants at most that.

| Key | Type | Meaning |
| --- | --- | --- |
| `name` | string | Required. The source of its tools, which keep the names the component gives them, each starting with one of its manifest's `tool_prefixes`. No other source's tools may use those prefixes: a component whose prefix is `<another source's name>_`, a prefix of the hub's own tools (`accounts_`, `browser_`, `code_`, `hub_`, `integrations_`, `memory_`, `schedules_`, `search_`, `services_`, `skill_`, `threads_`, `use_`, `user_`) or another component's is not loaded. |
| `path` | path | Required. The `.wasm` file. |
| `manifest` | path | The manifest. Default: the `.toml` file beside `path` with the same name (`calendar.wasm`, `calendar.toml`). |
| `sha256` | hex string | SHA-256 of the `.wasm` file. Set it with `manifest_sha256`, or neither for a component shipped with Fronde. |
| `manifest_sha256` | hex string | SHA-256 of the manifest. |
| `allow` | array | Origins the component may reach: `"https://cloud.example"`, or `{ origin = "http://192.168.1.10:5232", local = true }` for a server on this machine or the local network. Each must be one the manifest asks for, and listed once: origins are compared after normalising them, so `https://Cloud.example:443` is `https://cloud.example` and `http://0x7f.1` is `http://127.0.0.1`. An IP address on a local network needs `local = true` (`fronde check` says so); link-local (169.254.0.0/16, fe80::/10) and cloud metadata addresses are refused even then. A request the sandbox refuses is logged as a warning naming the component, the origin and the fix. |
| `settings` | table of strings | What the component reads, checked against the manifest's settings: unknown keys and missing required ones are errors. Never a secret: a URL setting with a user name or password in it is refused (put them in `credentials`). Fronde adds `timezone` from `[data]` when the manifest declares it and the table does not set it. |
| `credentials` | array of tables | Secrets Fronde adds to the component's requests, one per origin; see below. |

Paths are read from the configuration file's directory, like every relative path.

**Approval.** A component loads only when its files are approved, by their SHA-256:

- An entry with `sha256` and `manifest_sha256` is pinned to those files, whatever they are.
  Hashes in the entry always win.
- An entry with neither is approved when its files are exactly those of a component shipped
  with this build of Fronde: the binary carries the hashes of the components built with it
  (`/app/components` in the image, `components/dist` in a checkout). The log says
  `approved: shipped with this build`.
- An entry with neither is also approved when its files are ones you approved for this source
  name, stored in `fronde.db`. Each such approval holds the source's name and both hashes, so it
  approves neither another entry nor changed files. The log says
  `approved: by the owner, stored in the database`. Fronde reads these approvals when it starts:
  one stored later applies at the next start, and one removed while Fronde runs keeps approving
  until the next start, even when the supervisor restarts the component. Approving a component
  from the chat is planned; nothing stores an approval yet.
- Anything else is refused. A path never approves anything.

`fronde check` prints both hashes of each component and which approval applied. For a component
from elsewhere, copy the hashes into the entry once you have read the manifest. When a pinned
file changes, such as after an update, the component is skipped with a warning until you check
the new manifest and copy the new hashes.

**Credentials.** Each `[[sources.credentials]]` table names an `origin` from `allow` and exactly
one of:

| Key | Type | Meaning |
| --- | --- | --- |
| `basic` | `{ username = "…", password = secret }` | Sent as `Authorization: Basic …`. |
| `bearer` | secret | Sent as `Authorization: Bearer …`. |

The secret may be `{ stored = "name" }`, a secret stored with `fronde secret set`. It is opened
when the component starts, and only for a credential whose `origin` is the one the secret was
stored for, both normalised: a secret stored for `https://other.example` is refused for
`https://cloud.example`, with the `fronde secret set` command that stores it for the right one.
A missing one is refused with the same command. An expired one (see
[`fronde secret set --expires`](command-line.md#fronde-secret)) is refused too: the message says
when it expired and how to store it again.

The manifest must ask for a credential of that kind for that origin. A credential travels only
over https, or plain http to this machine (`localhost`, `127.0.0.1`, `::1`, `::ffff:127.0.0.1`;
not `localhost.` nor `0.0.0.0`), and only when the name resolves to loopback addresses alone: a
server on the local network needs https. In Docker, this machine is the container: a server on
the Docker host (`host.docker.internal`) needs https too.

```toml
[[sources]]
kind = "component"
name = "calendar"
path = "/app/components/calendar.wasm"
allow = ["https://cloud.example"]

[sources.settings]
events_url = "https://cloud.example/remote.php/dav/calendars/alex/personal/"
reminders_url = "https://cloud.example/remote.php/dav/calendars/alex/tasks/"

[[sources.credentials]]
origin = "https://cloud.example"
basic = { username = "alex", password = { env = "FRONDE_CALDAV_PASSWORD" } }
```

A component that fails to load (bad file, files not approved, a grant its manifest does not ask
for, a credential over plain http to another machine, a tool prefix another source uses, a
missing secret) is skipped with a warning, and the rest of Fronde starts. `fronde check` reports
the same problems as errors, except those only compiling the component finds (a file that is not
a component, imports it may not have, tools outside its prefixes).

A component whose stored secret is missing, expired, or stored for another origin, is not skipped: Fronde
tries it again, after 2 seconds, then waiting twice as long each time up to a minute, and reads
the stored secrets again at each try. Store the secret with `fronde secret set` while Fronde runs
and the component starts within a minute, with no restart. If a try then fails for another
reason, such as a master key that does not open the stored secrets, the component is skipped as
above and not tried again. A component that started keeps the value it read: after changing a
stored secret, or after it expires, restart Fronde.

## `[python]`

Optional. With it, Fronde serves `code_run_python`, which runs Python in a sandbox for
calculations. On a node with chat enabled it also serves `code_run_python_plan` to preview
matches in a turn started by the owner's chat message (see [Tools](tools.md#preview-matches)).
Without `[python]`, neither tool is available.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | required | The Python runtime: `python.wasm` and the standard library under `lib/`, as `mise run python` lays them out in `python/`. The container image has it at `/app/python`. A relative path is read from the configuration file's directory. |

```toml
[python]
dir = "/app/python"
```

At start, Fronde checks that `python.wasm` is the CPython build it pins and compiles it, which
takes about a second. If that fails (another build, a missing directory), both tools are left out
with a warning and the rest of Fronde starts. `fronde check` loads it the same way and prints
`python: approved (CPython 3.15.2)`, or the error.

## `[browser]`

Optional. What the node offers to the
[browser extension](../how-to/install-the-browser-extension.md).

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `firefox_package` | path | none | The signed Firefox package (`.xpi`) that the node serves to the signed-in owner at `/auth/browser/fronde.xpi`. Without this key, the node serves the newest `.xpi` file of `FRONDE_EXTENSION_ROOT`. Without a package, the install card gives the manual steps. The node reads the file at each request. |

```toml
[browser]
firefox_package = "fronde.xpi"
```

## `[web]`

Optional. With it, Fronde serves the chat at `/` and runs its agent. Without it, the server is
only the hub: `/health` and `/mcp`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `password` | secret | required without `auth` | The password of the sign-in page, `{ file = "…" }` or `{ env = "…" }`, never stored. Must not be empty, and must not be `server.token`: Fronde refuses the same file, variable or value. `fronde check` warns when it is shorter than 12 characters. Changing it signs every browser out. The [settings page](../how-to/use-the-settings-page.md#password) writes a new one to the file of `{ file = "…" }`. |
| `auth` | `"none"` | none | Turns signing in off. Accepted only while `[server] listen` is a loopback address, and refused beside `password`. Fronde then answers only requests for `localhost` or a loopback address, and warns at each start: every user and every process of this machine can use the chat and answer its cards. |
| `secure_cookie` | boolean | `false` | Mark the sign-in cookie `Secure`. Set it to `true` when the page is served over https. |
| `mode` | `"developer"` or `"simple"` | `"developer"` | What the web interface shows. `"simple"` shows one conversation and its cards, see [Use the simple mode](../how-to/use-simple-mode.md). It changes nothing in what Fronde or its agents do. |
| `attachment_size` | size | `"20M"` | The most bytes one [file sent with a message](../how-to/send-files.md) may have: a number with an optional `K`, `M`, `G` or `T` (powers of 1024). `"none"` is refused. |

```toml
[web]
password = { file = "fronde.password" }
```

With a [Git task](../how-to/work-on-a-git-project.md) still bound, serving the chat requires
a password and the Linux agent sandbox. `fronde check` and `fronde serve` refuse
`auth = "none"` or `[agent] sandbox = false` until you detach the last task.

One Fronde serves one person. A `[users]` table, which an earlier version used for several people,
is refused: remove it and set `[web] password`.

## `[links.<name>]`

Optional. Each table is a link to one target: a `fronde-central` (see
[Set up a central](../how-to/set-up-a-central.md)) or another node (see
[Pair two machines](../how-to/pair-two-machines.md)). The node connects to each target and
serves its chat to its owner through it. `fronde link` writes these tables, and
`fronde route` changes their routes. A link needs `[web]`. The name has 1 to 64 letters,
digits, `-`, `_` or `.`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `routes` | list of URLs | required | The addresses of the target, in order of preference, each with no path, such as `https://central.example`. An address uses https. It can use plain http only for this machine: `127.0.0.0/8`, `::1` or `localhost`. |
| `token` | secret | required | The node token. `fronde link` stores it as `{ stored = "<name>" }`, bound to the name of the link: after a rename of the table, link again. An operator can supply the token from a file or environment variable. |

```toml
[links.maison]
routes = ["https://desktop.local.example.org", "https://desktop.example.org"]
token = { stored = "maison" }
```

At each connection the node tries the routes in order and takes the first that answers. It
returns to an earlier route at its next connection after that route answers again. A route that
refuses the token (status `401`) does not get it again until the node restarts, and the node
logs it. The node stops a link when every route refused the token (the target removed the node);
the rest of the node keeps running. The node reads the tokens once, at start. Requests that come through a link skip
`[web] password`: the target signed the owner in. The node trusts a request in this way only on
its connections to its targets: its own listener does not accept relayed requests and keeps its
usual sign-in.

### `[central]`

An earlier version wrote one `[central]` table, with `url` and `token`. The node still reads it,
as the link `central` with one route. A stored token of `[central]` must be stored for the
central's address. It has one address: `fronde route` refuses it. `fronde link` replaces the
table with `[links.central]`.

## `[accounts.<name>]`

Optional. The provider subscriptions the agents sign in with, one section per account. Every
agent Fronde starts for a thread (your threads, their sub-agents, the turns a sub-agent's result
wakes) signs in with an account. A Claude account signs in with its token, which Fronde reads
again at each start of an agent. A Codex account signs in by device code and keeps its sign-in in
its own Codex home (see [Connect a Codex account](../how-to/connect-a-codex-account.md)).
An Antigravity account signs in with an authorization code from Google and keeps its
sign-in in its own Gemini directory. See
[Connect an Antigravity account](../how-to/connect-an-antigravity-account.md). An OpenCode account
connects model providers with API keys or with sign-ins that OpenCode runs. See
[Connect an OpenCode account](../how-to/connect-an-opencode-account.md).
The [settings page](../how-to/use-the-settings-page.md#accounts) adds and removes sections.

The **default provider** is the first configured provider in this order: Claude, Codex,
Antigravity, OpenCode. The legacy form supplies a Claude account. The threads you start from the page use
the default provider. The main conversation keeps its provider while that provider has an
account. If its provider has no account when Fronde starts, it moves to the default provider and
loses its account pick, model and agent session. The next message starts a new session.
A sub-agent runs on its parent's provider or on the one `threads_start` names. Antigravity runs
only on turns you start.

A provider can have several accounts, such as a personal one and one for work. One of them is its
**default**. Each thread runs on the account picked for it, kept with the thread, else on the
default of its provider. Fronde looks up the default at each start, so a default changed in the
file applies after a restart. To select a sub-agent's account, pass `account` to `threads_start`.
If you omit it, the sub-agent inherits its parent's account on the same provider. A pick that
names an account no longer in the file runs on the default. Picking an account from the page is
**planned**.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `provider` | string | required | The provider of the account. Use `"claude"`, `"codex"`, `"agy"` (Antigravity) or `"opencode"`. |
| `default` | boolean | `false` | Whether the account is its provider's default. The only account of a provider is its default, whatever this key says. |
| `oauth_token` | secret | required on Claude | The token `claude setup-token` prints, run in your own home and signed in with the Claude account of the subscription: `{ stored = "…" }` (stored with `fronde secret set <name> --origin https://api.anthropic.com`), `{ file = "…" }` or `{ env = "…" }`. Fronde reads it at each start of an agent that runs on the account and gives it as `CLAUDE_CODE_OAUTH_TOKEN`, through the environment only. Codex and Antigravity accounts sign in with `fronde account login <name>` or on a card in the chat. Omit this setting for those accounts. |
| `api_keys` | table of secrets | `{}` | OpenCode only. The API key of each model provider, by OpenCode's id: `{ stored = "…" }` (stored for `https://opencode.ai`), `{ file = "…" }` or `{ env = "…" }`. Fronde reads each key at each start of an agent. |
| `sign_in` | array of strings | `[]` | OpenCode only. The model providers that OpenCode signs in itself: `"github-copilot"`, `"openai"` (ChatGPT) or `"xai"`. |
| `model` | string | OpenCode's choice | OpenCode only. The model of the account's threads that name none, as `provider/model`: the provider is one the account connects, and the model part may hold more slashes (`openrouter/anthropic/claude-sonnet-4.5`). A thread's own model wins. A model that OpenCode does not offer fails the turn. |

The name matches `^[a-z][a-z0-9_]{0,63}$`. Fronde refuses, naming the keys:

- two accounts of one provider with `default = true`;
- two or more accounts of one provider with none marked `default = true`;
- a source reading the secret of an account, of `server.token`, of `[web] password` or of the
  master key: each of those is Fronde's own, and `[agent] env` sets none of their variables;
- a Claude account without `oauth_token`, or a Codex, Antigravity or OpenCode account with one;
- `api_keys`, `sign_in` or `model` on an account that is not on OpenCode;
- a `model` that is not written `provider/model`, or whose provider the account does not connect;
- an OpenCode account that connects a model provider both ways, a `sign_in` id that Fronde does
  not offer, or an id listed twice;
- `[agent] oauth_token` with `[accounts]`: move the token to an account;
- `owner`, `users` or `default_for`, which earlier versions used to share accounts: remove them,
  and mark one account of each provider `default = true`.

```toml
[accounts.personal]
provider = "claude"
default = true
oauth_token = { stored = "claude_personal" }

[accounts.work]
provider = "claude"
oauth_token = { stored = "claude_work" }

[accounts.chatgpt]
provider = "codex"

[accounts.router]
provider = "opencode"
sign_in = ["github-copilot"]
api_keys = { openrouter = { stored = "openrouter" } }
model = "openrouter/anthropic/claude-sonnet-4.5"
```

### The legacy form

A file without `[accounts]` keeps working, and is never rewritten: Fronde reads it as one account,
named `claude`, on Claude, whose token is `[agent] oauth_token`; without it,
`CLAUDE_CODE_OAUTH_TOKEN` when Fronde's own environment holds it (the
[Docker](../how-to/run-in-docker.md) set-up), which Fronde reads and gives the agent as an
account's token, with a warning at start saying to name it; without either, the agent starts
unsigned and uses the sign-in kept in its home.

With `[accounts]`, `fronde check` and `fronde serve` refuse to start while Fronde's environment
holds a variable an agent signs in with (`CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_API_KEY`,
`ANTHROPIC_AUTH_TOKEN`, `AWS_BEARER_TOKEN_BEDROCK`) that no account names as `{ env = "…" }`,
saying which, never its value. Whatever the form, no agent inherits these variables, nor any
`ANTHROPIC_*` or `CLAUDE_CODE_USE_*`: an agent's token is only its account's, given by Fronde.
Nor does any agent inherit Codex's (`OPENAI_*`, `CODEX_*`, `DEFAULT_AUTH_REQUEST`,
`MODEL_PROVIDER`, `APP_SERVER_LOGS`): Codex uses no API key, and Fronde sets `CODEX_HOME` itself.
Nor does any agent inherit `OPENCODE_*`.
Fronde does not refuse to start when its environment holds one of these. This legacy account and accounts on Codex or Antigravity can omit `oauth_token`. `fronde check` says which it read (see
[Command line](command-line.md#fronde-check)).

## `[agent]`

Optional. The agent Fronde runs for the chat, over ACP on standard input and output. It is
started on the first message, and only when `[web]` is set. These settings apply to every
provider, except `command` and `oauth_token`, which are Claude's. Codex runs `codex-acp`, found on
the agent's `PATH` (`mise run agent` and the container image put it there). OpenCode runs
`opencode acp` from the same place. Antigravity runs `agy acp` from the agent's `PATH`. Install it with `mise run agent-antigravity`. Fronde
refuses a `[providers]` table and refuses `agy` in [`threads_start`](tools.md#threads).

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `command` | array of strings | `["claude-agent-acp"]` | Program and arguments. A bare name is looked up on the `PATH`, which does not include `agent/node_modules/.bin` outside `mise exec`: use the adapter's full path (`fronde init` writes it when it finds it). `fronde check` warns when the program is not found. |
| `env` | table of strings | `{}` | Extra environment variables, in plain text: never a secret. The agent does not inherit Fronde's environment: it gets `PATH`, the locale (`LANG`, `LANGUAGE`, `LC_*`), `TZ`, the proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, in either case) and CA variables (`NODE_EXTRA_CA_CERTS`, `SSL_CERT_FILE`, `SSL_CERT_DIR`) when set, these, and `HOME` and `TMPDIR`, which Fronde sets to its own home (see [Data directory](data-directory.md)). Fronde prepends the executable directory to `PATH` and sets `FRONDE_URL` and `PYTHONPATH` for the thread. Never a `{ env = "…" }` secret's value, even when the variable name matches. No `CLAUDE_*` variable is inherited: set the ones the agent needs here (`CLAUDE_CODE_EXECUTABLE`). `HOME`, `TMPDIR`, `CREDENTIALS_DIRECTORY`, `CLAUDE_CONFIG_DIR` (one Claude directory would sign every thread in alike), `XDG_*` and `DBUS_*` cannot be set here, nor the variables that decide how an agent signs in (`CLAUDE_CODE_OAUTH_TOKEN`, `AWS_BEARER_TOKEN_BEDROCK`, any `ANTHROPIC_*`, `CLAUDE_CODE_USE_*`, `CLAUDE_CODE_OAUTH_*`, `CLAUDE_CODE_API_KEY_*` or `CLAUDE_CODE_CLIENT_*`, and for Codex any `OPENAI_*` or `CODEX_*`, `DEFAULT_AUTH_REQUEST`, `MODEL_PROVIDER` and `APP_SERVER_LOGS`, and any `OPENCODE_*`): only an account signs an agent in. An agent on a Codex account also gets `CODEX_HOME` (its account's Codex home), `NO_BROWSER=1` and `INITIAL_AGENT_MODE=agent-full-access`. |
| `sandbox` | boolean | `true` | On Linux, confine the agent with Landlock and seccomp (see [Where the agent runs](../explanation/security.md#where-the-agent-runs)). On a kernel that cannot (no Landlock, or ABI 1 or 2, before Linux 6.2), the agent does not start. `false` runs it unconfined, with access to everything your user can read and write, and Fronde logs a warning at every start; it is refused once `[accounts]` has a second account: an unconfined agent signed in with one could read the other's credential. [`exec_in_folder`](tools.md#a-command-in-another-folder) is offered only with the sandbox. |
| `read` | array of paths | `[]` | More directories the confined agent may read and run programs from, besides the system's, its `PATH` and the adapter's install. A relative path is read from the configuration file's directory. One that equals or contains the data directory, the configuration's directory, a secret file or systemd's credentials is an error. Use it for a Claude Code installed elsewhere (`CLAUDE_CODE_EXECUTABLE`) or a Node.js outside the `PATH`. |
| `oauth_token` | secret | none | The legacy form of the account (see [The legacy form](#the-legacy-form)): the token `claude setup-token` prints, as `{ file = "…" }`, `{ env = "…" }` or `{ stored = "…" }` (stored with `fronde secret set <name> --origin https://api.anthropic.com`). Fronde reads it at each start of the agent and gives it as `CLAUDE_CODE_OAUTH_TOKEN`, through its environment only. Refused with `[accounts]`. See [Sign Fronde in to Claude](../how-to/sign-in-to-claude.md). |

Fronde also drops the `GEMINI_`, `GOOGLE_`, `AGY_`, `ANTIGRAVITY_`, `JETSKI_`,
`CLOUDSDK_` and `CLOUD_CODE_` variables from every agent's environment and refuses them in
`[agent] env`. For Antigravity, Fronde sets `AGY_CLI_DISABLE_AUTO_UPDATE=true` and disables
the D-Bus keyring.

On other systems, the agent runs unconfined. On Windows, Fronde also sets `USERPROFILE` to the thread's home.

Delete `[agent] builtin_tools` from existing configurations. The shell and file tools are always on.

`[agent]` has no setting for the model. A thread runs on the model it was given. A thread without
one runs on its OpenCode account's `model`, when the account names one, else on the agent's
default. Fronde chooses the model through the session's config options (see
[How Fronde works](../explanation/architecture.md#providers-and-models)).

```toml
[agent]
command = ["claude-agent-acp"]
env = { CLAUDE_CODE_EXECUTABLE = "/home/alex/.local/bin/claude" }
sandbox = true
# The installed Claude Code: ~/.local/bin/claude links into ~/.local/share/claude.
read = ["/home/alex/.local/share/claude"]
```

### `[agent.limits]`

Optional. What the agent, with everything it starts, may use of the machine. When a systemd
user manager answers, Fronde starts the agent in a systemd scope under `fronde-agents.slice`
with these limits (see [Run as a service](../how-to/run-as-a-service.md#the-agents-scope)).
Without one, as in a container, they do not apply: give the container its own limits (see
[Run in Docker](../how-to/run-in-docker.md#limits)). Either way, the kernel kills the agent
before Fronde when memory runs out (`oom_score_adj` 1000), and the agent writes no core dump.
On Linux, `memory`, `cpus` and `tasks` also apply to each MCP command source when systemd
can create its scope. Command sources use their own slice.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `memory` | size or `"none"` | `"2G"` | The most memory it may use (`MemoryMax`), as a number of bytes or with `K`, `M`, `G` or `T` (powers of 1024). Past three quarters of it (`MemoryHigh`), the kernel reclaims its memory first; at the limit, it is OOM-killed. |
| `cpus` | number or `"none"` | `2` | How many CPUs' worth of time it may use (`CPUQuota`, 100 % per CPU): `0.5` is half of one. At least `0.01`. |
| `tasks` | integer or `"none"` | `512` | How many processes and threads it may run at once (`TasksMax`). Node.js and Claude Code use a few dozen. |
| `total_memory` | size or `"none"` | `"4G"` | The most memory all the agents together may use: Fronde sets it at start as the `MemoryMax` of `fronde-agents.slice`, with `MemoryHigh` at three quarters (`systemctl --user set-property --runtime`). `"none"` leaves the slice uncapped. Only with a scope; without one, `[threads] max_running` and the container's limits are the budget. |

`"none"` leaves out that limit: the slice's and systemd's own defaults then apply (systemd caps
a user's tasks at 15 % of the system's by default). With all three `"none"`, Fronde starts no
scope. If `systemd-run` is there but the user manager makes no scope, the agent starts without
one, and Fronde logs a warning saying why; the limits are a safeguard for the machine, not part
of the agent's confinement, which never depends on systemd. `fronde check` and the start log
say which applies (`agent limits: …`).

```toml
[agent.limits]
memory = "4G"
cpus = 1.5
tasks = "none"
```

## `[threads]`

Optional. Each conversation (thread) has its own agent process, started on its first message.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `max_running` | integer, 1 to 1000 | `3` | How many agent processes run at once, the main thread's included; at least 1. When none is free, Fronde stops the agent idle for the longest time; when every agent is in a turn, the message waits, its thread shows « En attente : d'autres conversations utilisent l'agent. », and it starts once another turn ends (Stop gives up the wait). Threads you did not start (the sub-agents an agent starts with [`threads_start`](tools.md#threads); an outside client's are planned) share all of them but one, kept for yours, and never stop the agent of one of your threads: a sub-agent then waits until a turn ends or an idle agent of yours stops after `idle_stop`. With `1`, no place is kept, and a sub-agent may stop your idle agent. |
| `idle_stop` | duration | `"10m"` | How long an agent is kept after its turn ends without a new message (`"90s"`, `"1h 30m"`). It then stops, freeing its place and revoking its hub token; the next message starts it again and resumes its session. |
| `max_depth` | integer, 0 to 3 | `1` | How deep a thread may be and still start sub-agents. Your threads are at depth 0, their sub-agents at 1: with `1`, your threads may delegate and their sub-agents may not; with `2`, a sub-agent may start sub-agents of its own, which may not; `0` turns sub-agents off. Past it, `threads_start` and `threads_send` are hidden and refused. |
| `children_running` | integer, 1 to 1000 | `3` | How many sub-agents one thread may have in a turn at once, those waiting for an agent included. It bounds how much work one agent can set going in parallel, and the queue behind the pool's slots (`max_running`): the sub-agents of every thread share them. |
| `proposal_review_tool_calls` | nonnegative integer | `8` | Send one proposal review after a successful delegated task or when a successful turn has more than this many tool calls. The account reserve also applies. Zero turns off both triggers. An Antigravity thread gets no proposal review. |
| `reserve` | percentage, `"0%"` to `"100%"` | `"30%"` | The share of each subscription window (5 hours, and weekly for all models) kept for you. Once a window's use reaches `100%` minus it (70 % by default), as the provider's latest reading says, `threads_start` and `threads_send` are refused, even from a turn you started, naming the window, its use, this setting and the reset time, and sub-agents' results wait for your next message instead of waking their thread. Your own messages always run, and turns already running go on. While a reading decides, `children_per_day` and `child_turns_per_day` do not apply; `"0%"` turns the reserve off and leaves them. See [Threads and sub-agents](../explanation/threads.md#what-background-work-may-spend). |
| `children_per_day` | integer, 1 to 1000 | `30` | How many sub-agents all threads together may start in the last 24 hours, counted from the database; archiving one frees no place. It bounds how many tasks an agent can start in the background over a day. It applies only when no usage reading decides (see `reserve`). |
| `children_kept` | integer, 1 to 1000 | `200` | How many sub-agents one thread may keep not archived. Only a guard against clutter in the thread list; archiving a sub-agent frees its place. |
| `child_turns_per_day` | integer, 1 to 1000 | `100` | How many turns of sub-agents all threads together may start in the last 24 hours, counted from the threads' streams: each sub-agent's task and each `threads_send`. It bounds how much an agent can keep sub-agents working over a day, whether it starts new ones or sends messages to the same. It applies only when no usage reading decides (see `reserve`). |
| `child_turn_timeout` | duration, at most `"24h"` | `"30m"` | How long one turn of a sub-agent may run once its agent has it (the wait for an agent slot does not count). Past it the turn is stopped as Stop does, with the notice « Délai dépassé » in the sub-agent's thread, and its parent is told it ended `cancelled`. A turn of yours that a sub-agent's result woke is capped the same way; the turns your messages start are not. The thread of a scheduled run and its sub-agents have a longer limit, see [`[schedules]`](#schedules). |
| `wakes_without_owner` | integer, 1 to 1000 | `10` | How many turns a thread may be woken by its sub-agents' results since your last message in it. The results that come next are held: the thread says how many wait, and your next message carries them to the agent and starts the count again. It ends a chain of wakes that a sub-agent's answer could keep going without you. |

The agent with its Claude Code uses about 0.3 to 0.45 GiB before its first turn (measured, see
[Architecture](../explanation/architecture.md#threads)), more during a long conversation:
`max_running` times about 0.6 GiB fits within the default `total_memory` of 4 GiB.

The limits on sub-agents are there for your subscription's quota. A sub-agent spends it in
the background, without you in the loop, and an agent may be steered by what it reads (a web page,
a mail: a prompt injection) into starting many. Fronde enforces them whatever the agent is told;
each refusal names the setting to change. Together they bound that spending; they do not make it
nothing. `reserve` reads the quota itself, from the provider's usage windows; the daily counts
stand in for it when no reading decides (see
[Threads and sub-agents](../explanation/threads.md#limits)).

```toml
[threads]
max_running = 3
idle_stop = "10m"
max_depth = 1
children_running = 3
reserve = "30%"
children_per_day = 30
children_kept = 200
child_turns_per_day = 100
child_turn_timeout = "30m"
wakes_without_owner = 10
```

### `[threads.team]`

Fronde uses this policy for a `threads_start` call with a `kind`. Each kind has a ladder.
Each step is a list of model choices. Fronde tries the steps in order. Within a step it divides
the known headroom of each account by one plus its number of running or queued turns. It
prefers the largest share, then the account with fewer active turns. When usage is unknown,
the daily limits apply. An empty ladder prevents starts of that kind.

| Setting | Default |
| --- | --- |
| `lookup` | Haiku |
| `mechanical` | Haiku, then Sonnet |
| `implement` | Sonnet, then Opus |
| `hard` | Opus |
| `review` | Sonnet, then Opus. An automatic review skips every author's model. |
| `cross_review` | `true`. Review workspace changes from implementation and mechanical tasks. |
| `escalate` | `true`. Retry after a failure or rejection. |
| `review_rejections` | `2`. Rejections on one step before moving to the next step. Set a number from 1 to 255. |

The owner's [review rule](../how-to/use-the-settings-page.md#delegated-work) can stop
author retries after the first rejection. It cannot enable a retry the node disallows.

Each choice has a configured `provider` and a model identifier in `model`. A choice cannot use
`agy`: Antigravity runs only on turns the owner starts. An optional
`model_prefix` makes Fronde try the first catalog entry with that prefix if there is no exact
match. When a Claude Code choice uses a family alias and its standard prefix, such as `sonnet`
and `claude-sonnet-`, Fronde also accepts catalog identifiers in that family, such as context
variants and full identifiers with the version before the family. The `default` catalog
entry does not identify a family.

Routing uses the provider's last recorded catalog. With an empty catalog it can try the
configured ID. When the session opens, a new team task or an author retry can match its
prefix against the fresh catalog if the selected ID is absent. An automatic
reviewer must keep the ID selected when Fronde checked it against the authors' models.
It cannot switch to another member of the family in that session. In either case, the
adapter must offer and confirm the final ID before Fronde sends the prompt for that
attempt. The policy may choose another route for a separate attempt.

The installed adapter was inspected for its catalog format. Availability on live subscription
accounts remains unverified.

```toml
[threads.team]
cross_review = true
escalate = true
review_rejections = 2
implement = [
  [{ provider = "claude", model = "sonnet", model_prefix = "claude-sonnet-" }],
  [{ provider = "claude", model = "opus", model_prefix = "claude-opus-" }],
]
```

The configuration loader rejects `agy`, unknown providers, blank model identifiers and a
rejection threshold outside 1 to 255.

Set only the values you want to change. Restart Fronde to apply the policy.

## `[schedules]`

Optional. The scheduler runs when the node serves the chat.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `wait_timeout` | duration | `"24h"` | Maximum time that a scheduled run, or a sub-agent of it, waits on a card, measured from the time the card opens. Use a positive duration such as `"30m"`. The scheduler checks waiting cards every five seconds. These cards stay open for this time and one more hour, whatever their usual timeout. A turn of a run runs at most `[threads] child_turn_timeout` plus this time. |

A schedule uses `[data] timezone` and the background reserve in `[threads] reserve`.
See [Scheduling](../explanation/scheduling.md).


## Environment variables

| Variable | Meaning |
| --- | --- |
| `FRONDE_EXTENSION_ROOT` | Directory of the signed browser extension packages. Default `extension/dist/signed`, relative to the working directory. `[browser] firefox_package` replaces it. |
| `FRONDE_SITE_ROOT` | Directory of the built web interface. Default `interface/dist`, relative to the working directory. Build the interface with `mise run interface-build`. |
| `RUST_LOG` | Log filter, such as `debug` or `fronde_hub=debug`. Default `info`. The WebSocket library's targets (`tungstenite`, `tokio_tungstenite`) stay off whatever it says: they would log the chat's messages, secrets typed in a card included. |
| `FRONDE_KEYCHAIN` | `off` makes the platform's keychain absent, for tests and development (see [`[secrets]`](#secrets-1)); Fronde warns at start while it is set. |
| `CLAUDE_CODE_OAUTH_TOKEN` | The token from `claude setup-token`, read by Fronde as the legacy form's account when the file has neither `[accounts]` nor `[agent] oauth_token` (see [The legacy form](#the-legacy-form)); never inherited by an agent as it is. Prefer naming it, as `oauth_token = { env = "CLAUDE_CODE_OAUTH_TOKEN" }` in an account. |
