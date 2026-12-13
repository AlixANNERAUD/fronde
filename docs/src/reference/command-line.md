# Command line

```text
fronde <command> [options]
```

Commands that read a configuration take it with `--config <file>` (optional with `fronde.toml` as
the default for `init` and `service install`). Logs go to standard error, filtered by `RUST_LOG`
(default `info`). A command exits with 0 on success and 1 on failure, printing `error: …` with
the cause, except `service status`, which passes `systemctl`'s exit code through.

## `fronde init`

```text
fronde init [--config <file>] [--force]
```

Writes a minimal native configuration, `fronde.toml` by default, and two secrets next to it:
`fronde_token` (32 random bytes in hex) and `fronde_password` (a generated passphrase, printed
once on the terminal). Every file is created with mode 0600. The configuration listens on
`127.0.0.1:8484`, leaves `[data] dir` out (see the [default](configuration.md#data)), takes the
time zone from the system (`UTC` when it cannot tell) and the user name from `$USER`, and refers
to the secrets by relative paths. If `agent/node_modules/.bin/claude-agent-acp` exists in the
current directory (after `mise run agent`), its absolute path becomes `[agent] command`;
otherwise `init` suggests `mise run agent`. It ends by printing the commands to run next.

It refuses to overwrite any of the three files unless `--force` is given, which makes a new token
and password.

## `fronde serve`

Starts the server: opens the memory, registers the tools, connects to upstream MCP servers in the
background, and serves HTTP on `[server] listen`. With `[web]`, it also serves the chat and runs
the agent. It stops on Ctrl+C.

On Linux, it first makes its process non-dumpable and sets `RLIMIT_CORE` to 0, so that no core
dump, ptrace or `/proc/<pid>/mem` read by another process of the same user can reach its secrets
(see [Security model](../explanation/security.md#core-dumps-and-other-processes)). Set
`FRONDE_ALLOW_CORE_DUMPS=1` to skip this when debugging a crash.

A `fronde` binary built with the test hooks of its crates (their `testing` feature, which a
workspace build with its tests, `--all-targets`, turns on) refuses to start, and so does
`fronde check`, naming the crates: those hooks let a tool call skip its gate and fake the
keychain. Build it alone, `cargo build --release --package fronde`, as `mise run build` does.
Cargo's own test runs, which set `CARGO_MANIFEST_DIR`, are let through.

`fronde __confine` is internal: it is how `serve` starts its agent (see
[Security model](../explanation/security.md#the-agents-environment)). It is not meant to be run by
hand.

## `fronde-desktop`

```text
fronde-desktop [--hidden] [--quit]
fronde-desktop <command> [options]
```

The [desktop application](../how-to/install-the-desktop-application.md). Without an argument it
starts its node and opens its window, or opens the window of the application that runs.
`--hidden` starts without the window, and `--quit` stops the application that runs. Any other
argument goes to the `fronde` command line: `fronde-desktop check --config <file>` is
`fronde check --config <file>`. The binary also runs as `fronde` when a link of that name starts
it, which is what agents do.

## `fronde check`

Validates the configuration and exits. It parses the file, then reads every secret: the server
token (at least 32 characters), with `[web]` each user's password (not empty), the upstream tokens and the
components' credentials. For each component it prints the SHA-256 of its `.wasm` file and of its
manifest, then checks it as `serve` would before loading it (approval, grants within its
manifest, settings, tool prefixes, credentials over https) and prints which approval applied:
`approved: shipped with this build (calendar)`, `approved: pinned by the hashes in its entry` or
`approved: by the owner, stored in the database`. For each credential that names a stored secret
(`{ stored = "…" }`) it then prints `source <name>: credential for <origin>: stored secret <secret>
opens, stored for this origin`, never the value; a secret that is not stored, one stored for
another origin, or one that does not open is an error saying how to fix it. It reads the
approvals and secrets stored in `fronde.db` when the data directory has one, and checks the master
key against them, from the backend `serve` would use, as `serve` does at start; when secrets are
stored it prints `secrets: master key from <place> (<backend>), opens the stored secrets` (a key an earlier version left in the data directory
is read there and not moved: `serve` moves it), and never creates, updates or writes the
database: it opens it read-only, reads every row it needs, then lets it go before it asks the
key's backend. When Fronde is not running and SQLite's `-wal` and `-shm` files are absent, it
reads the database file alone, as immutable, and leaves no file behind; should another command
(`fronde secret set`, say) write the database meanwhile, it reads it again the usual way, which
may leave an empty `-wal` and a `-shm` behind. Otherwise it reads through the `-wal` and `-shm`
already there, beside the running Fronde. A database an older Fronde left without the approvals
or secrets table has no stored approval or secret, which is what `serve` would find after
updating it. With
`[python]`, it checks that `python.wasm` is the pinned build and compiles it, then prints
`python: approved (CPython 3.15.2)`. With `[web]`, it prints what the agent's sandbox covers on
this kernel, such as `agent sandbox: Landlock ABI 6 (files, TCP ports 443 53 8484, device ioctls,
signals and abstract sockets); seccomp: only TCP, UDP, netlink route sockets and connected Unix
stream or sequenced packet pairs, no io_uring`, followed by `the agent cannot start` on a
kernel without Landlock or seccomp (`agent sandbox: off ([agent] sandbox = false): the agent
runs unconfined, which only a configuration with one account may choose` when it is off),
then what caps its resources: `agent limits: 2 GiB memory, 2 CPUs, 512 tasks, in a
systemd scope under fronde-agents.slice` once the systemd user manager made a scope like the
agent's (it starts one that runs `true`), or `agent limits: none (…)` with the reason, then how
many agents run at once and their memory together: `agents: at most 3 at once (one kept for your
own threads), stopped after 10m idle, 4 GiB for all of them (2 GiB each)`, then the limits on
sub-agents: `sub-agents: your threads may start sub-agents, theirs may not; 3 running at once per
thread, 200 kept per thread, 30m per turn, 10 wakes in a row without you; 30% of each subscription
window kept for you; 30 a day in all (100 turns), daily counts apply only without a usage
reading`, then one line per [account](configuration.md#accountsname) with its latest usage
reading, named by the account, read from the database opened read-only (a reading stored before
the `account/` scope included, which the next start moves): `usage: claude: 5 h 42 % (resets
16:40), week 18 % (resets Mon 24 Nov 09:00), read 12 min ago; background work allowed below 70%` (times in `[data] timezone`, the day added when it is
not today, rounded up to the minute; `use unknown (reset since the reading)` once a reset time has
passed; `background work paused
until 16:40 (5-hour window past the reserve's line, 70%)` past `[threads] reserve`), or `usage:
work: no reading yet; background work bounded by the daily counts` before that account's first
reading, or `usage: cannot read (the usage of work: …)` when its stored reading does not read, and
the check goes on (see [Usage and quotas](../explanation/subscriptions.md#usage-and-quotas)); the
start log prints the same lines; then one line per
[account](configuration.md#accountsname), `default` marked, never with its token (it first
refuses, with `[accounts]`, a sign-in variable in its environment that no account names):
`account personal (claude,
default): stored secret claude_personal opens, for https://api.anthropic.com` (opened as the
agent's start opens it, from the database read-only), `account work (claude): token from the file
/run/secrets/claude, read` or `… from the environment variable CLAUDE_TOKEN, read`; for the
[legacy form](configuration.md#the-legacy-form), `account claude (claude, default): token from the
file …, read ([agent] oauth_token, legacy form)`, `… token from Fronde's environment,
CLAUDE_CODE_OAUTH_TOKEN, read (legacy form)` or `…: no token: the agent starts unsigned (legacy
form)`; for a Codex account, `account chatgpt (codex, default): signed in (<data>/accounts/chatgpt/codex/auth.json
exists)` or `…: not signed in yet: run fronde account login chatgpt …`, which is not an error
(Fronde checks that the file exists and never reads it); for an OpenCode account, each API key and
sign-in, such as `account router (opencode, default): openrouter: stored secret openrouter opens;
github-copilot: signed in`. A token that does not read, or holds spaces or
line breaks, fails the check, and so does the default account's stored token not stored yet;
another account's not stored yet is a warning, `warning: stored secret claude_work not stored
yet: store it with fronde secret set …`. An expired stored secret fails the check as a missing
one does, and the message says when it expired; for an account that is not the default, it is a
warning. It also refuses a grant over Fronde's data or configuration
(see [Where the agent runs](../explanation/security.md#where-the-agent-runs)); it creates the
agent's `agent/` and `home/` in the data directory for that. It also checks that `[data] dir` can
be created and written:
it creates the directory (mode 0700), writes a probe file and removes it, and otherwise names the
path and the fix (set `[data] dir` to a directory you own, such as `~/.local/share/fronde`). A
`[server] listen` that is not an address is reported by the parse. When `[web]` is set and the
agent command is not found on `PATH` (or at the path given), it prints a warning, not an error.
With `[web] auth = "none"` it warns that every user and every process of the machine can use the
chat.
It prints `config OK` when all is well. It does not connect to anything.

## `fronde project`

Register an existing Git checkout and start [a task in a linked worktree](../how-to/work-on-a-git-project.md).
These are local owner commands, not MCP tools. Stop the node first.

```text
fronde project --config <file> add <name> <absolute-path> [--github <owner/repo>]
fronde project --config <file> list
fronde project --config <file> task <name> <title> [--base <revision>]
fronde project --config <file> tasks
fronde project --config <file> detach <thread>
fronde project --config <file> remove <name>
```

- `add` records a unique name and canonical checkout root. `--github` takes a repository
  name only, not a URL or token. `list` shows the registered projects.
- `task` makes a new root conversation on the default provider. Its worktree starts on
  a new branch `fronde/<thread>-<suffix>` at the commit resolved from `HEAD` (the default),
  a local branch name, a remote-tracking ref such as `refs/remotes/origin/main`, or a full
  commit ID. There is no fetch. `tasks` shows the bindings, including the paths and commits.
- `detach` forgets a task binding only after Git no longer lists its branch or worktree
  and the checkout path is absent. `remove` forgets a project with no bound tasks.
  Neither command removes a file, worktree, branch or conversation.

Creation requires Linux with the agent sandbox enabled and a password-protected developer
chat. Use a primary checkout outside
[protected folders](../how-to/let-the-agent-work-in-another-folder.md#folders-that-fronde-refuses).
Fronde checks the identity of its Git directory again before use. It ignores system and user
Git configuration, disables hooks and network transports and accepts only simple local
repository settings. It refuses includes, custom filters and worktree configuration. Use
a fresh ordinary clone for a repository with these settings. Submodules are not populated.

## `fronde secret`

Stores, lists and removes the secrets kept encrypted in `fronde.db`, scope `sources`, and
rotates or moves the master key that seals them (see
[Store a secret](../how-to/store-a-secret.md) and
[Security model](../explanation/security.md#stored-secrets)). Each command makes itself
non-dumpable on Linux, moves a master key an earlier version left in the data directory to its
place, and opens the database, each as `serve` does. `set`, `list` and `remove` work while
Fronde runs; `rotate-key` and `move-key` do not.

```text
fronde secret set <name> --origin <origin> [--expires <n>h|<n>d] --config <file>  < value
fronde secret list --config <file>
fronde secret remove <name> --config <file>
fronde secret rotate-key --config <file>
fronde secret move-key --to <file|keychain|systemd> --config <file>
```

- `set` reads the value from standard input, never from an argument, and refuses a terminal,
  which would echo it. One final line break (`\n` or `\r\n`) is dropped; an empty value, one
  that is not UTF-8 or one over 64 KiB is refused. The name is 1 to 64 letters, digits, `-`, `_`
  or `.`. The origin is `scheme://host[:port]` over http or https, stored as Fronde normalises it
  (`HTTPS://Cloud.Example:443` becomes `https://cloud.example`); the secret is bound to it.
  For a command source, use `--origin stdio:<source-name>`. Only that command source can
  open the secret through its `env` table.
  Setting a name again replaces its value, origin and expiry. `--expires` gives the secret a
  lifetime: a whole number of hours (`12h`) or days (`30d`), more than 0 and at most `3650d`.
  Anything else is refused before the value is read, without being quoted. Without `--expires`,
  the secret is kept until it is removed. A secret stored by name is always encrypted in the
  database, also when it expires within 24 hours. The first secret creates the master key in
  the backend `[secrets] backend` picks (see
  [Configuration](configuration.md#secrets-1)): with `auto`, a systemd credential when the
  command runs under one (read, never made), else the keychain (an error saying to unlock it if it
  is locked), else, with no keychain to reach, `master.key` beside the configuration file (or the
  file `[secrets] master_key` names), and prints where; while secrets are stored, a missing or different key, or a keychain that is
  locked or out of reach, is an error and no new key is made anywhere. Any argument besides the name and the options is refused, exit status 2,
  without being shown. It prints `stored secret <name> for <origin>`, followed by
  `, expires <time>` when the secret has an expiry.
- `list` deletes expired secrets across all scopes, then prints one line per secret in
  `sources`: its name, origin, last change (UTC) and expiry (`expires <time>` or `no expiry`),
  separated by tabs. It never prints values. `no stored secret` means only that `sources`
  is empty. Service credentials and link tokens have separate scopes.
- `remove` deletes expired secrets as `list` does, then removes the named secret from
  `sources`. It exits with 1 if no such secret remains. Fronde clears the key check only
  when no sealed secret remains in **any** scope. It keeps the recorded backend.
  See [Lost keys](data-directory.md#lost-keys).
- `rotate-key` makes a new master key, seals every stored secret (of every scope) and the key
  check again with it in one transaction, and puts it in place of the old one, in the same
  backend. It prints `rotated the master key <place>: <n> stored secret(s) sealed again with the
  new key`. A key in a systemd credential is refused: Fronde never writes one.
- `move-key --to <backend>` keeps the same key in another backend, `file` or `keychain`: it
  copies the key there, reads it back, checks that it opens the stored secrets, records the new
  backend, then removes the key from the old one, and prints both places. It is refused, with
  nothing changed, when nothing is stored, when the key is there already, when `[secrets]
  backend` names another backend than the target, when the target cannot be written (a locked or
  unreachable keychain, with the keychain's own error) or already holds a different key. `--to
  systemd` only explains how to make the credential yourself.

Both refuse to run while Fronde runs on the same data directory, and name the process that
holds it (`process <pid> (fronde serve)`); `serve` likewise refuses to start while either runs.
Both print where the key is, never the key. Each step is durable before the next, so that a
crash leaves a key that opens every stored secret; `serve` finishes an interrupted rotation when
it starts, with a warning in the log, and so does the next `rotate-key` or `move-key`. Until
then, `fronde check` and `fronde secret set` say that a rotation was interrupted.

A component's credential names a stored secret with `{ stored = "<name>" }` (see
[Configuration](configuration.md#kind--component)).

## `fronde account login`

```sh
fronde account login <name> --config fronde.toml
```

Signs the Codex account `<name>` in by device code (see
[Connect a Codex account](../how-to/connect-a-codex-account.md)). It makes the account's Codex
home, `<data>/accounts/<name>/codex` (mode 0700), writes its `config.toml`, and runs the Codex
CLI, `codex login --device-auth`, found on the agent's `PATH` (`[agent] env` `PATH`, else
Fronde's). The CLI never runs in the account's Codex home, which the account's agents can write.
It runs in a fresh staging home, `<data>/accounts/<name>/login`, with `CODEX_HOME` at
`<data>/accounts/<name>/login/codex`, which holds only Fronde's `config.toml`. It gets
`NO_BROWSER=1`, the `PATH`, and the locale, time zone, proxy and certificate variables, each from
`[agent] env`, else from Fronde's environment, never the variable of an `{ env = "…" }` secret.
When the sign-in completes, Fronde moves the new `auth.json` into the account's Codex home and
removes the staging home. The login stops after 16 minutes. The command prints
`Open <page> and enter the code <code>: it expires in 15 minutes.`, waits until the sign-in
completes, then prints `The Codex account <name> is signed in.`.

For Antigravity, the command runs `agy acp --login` in a private staging directory. Open
the page it prints and paste the authorization code or complete callback address at its
prompt. A successful sign-in replaces the account's credential file. See
[Connect an Antigravity account](../how-to/connect-an-antigravity-account.md).

For OpenCode, the command runs `opencode auth login` for each `sign_in` id of the account that
has no sign-in yet, or for each one when all have one. OpenCode asks its questions on the
terminal. See [Connect an OpenCode account](../how-to/connect-an-opencode-account.md).

Use the name of a Codex, Antigravity or OpenCode account in `[accounts]`. The command fails when the
code expires or is refused, or when another sign-in of the account holds
`<data>/accounts/<name>/login.lock`. Fronde may run at the same time. Agents read the new
sign-in at their next start.

## `fronde link`

```text
fronde link <address> [--route <address>]... --code <code> [--name <name>] [--link-name <name>] --config <file>
```

Pairs this node with a `fronde-central` (see [Set up a central](../how-to/set-up-a-central.md))
or with another node (see [Pair two machines](../how-to/pair-two-machines.md)). The code comes
from the target and works once within 10 minutes. `--route` gives another address of the same
target, and can be repeated. The command sends the code, the node's identifier, its name
(`--name`, the machine's host name by default) and its operating system through the first
address that answers. It stores the token that the target returns as the stored secret of the
link, and writes `[links.<name>]` into the configuration file. It keeps the rest of the file as
written.

`--link-name` names the link. Without it, the command reuses the name of a link that has one of
the addresses, so that linking again replaces that link. Else it makes a name from the host of
the first address. The configuration must have `[web]`. Stop the node before pairing. Start
`fronde serve` after the command succeeds.

## `fronde route`

```text
fronde route add <link> <address> --config <file>
fronde route remove <link> <address> --config <file>
```

Changes the addresses of a link in the configuration file. `add` puts the address after the
others. `remove` refuses to remove the last address: remove the `[links.<name>]` table to end a
link. Both refuse the `[central]` table: link again with `fronde link` to give that link several
addresses. Restart `fronde serve` after a change.

## `fronde pair code`

```text
fronde pair code --config <file>
```

Makes a one-time code that pairs another node with this one, valid 10 minutes, and writes it with
the `fronde link` command that uses it. `fronde serve` can run meanwhile. The configuration must
have `[web]`. The page *Mes connexions* of the node does the same.

## `fronde healthcheck`

Exits with 0 when the server configured in the file answers `GET /health` with a success within
5 seconds. A server listening on every interface (`0.0.0.0` or `::`) is reached over the loopback.
The container image uses it as its health check.

## `fronde service`

The `install`, `uninstall` and `status` commands manage Fronde as a systemd user service (`fronde.service`). See
[Run as a systemd service](../how-to/run-as-a-service.md).

```text
fronde service install [--config <file>] [--no-start] [--force]
fronde service uninstall
fronde service status
```

- `install` resolves the configuration file (default `fronde.toml`) and the running `fronde`
  binary to absolute paths, writes `$XDG_CONFIG_HOME/systemd/user/fronde.service` (falling back
  to `~/.config/systemd/user/fronde.service`) with mode 0644, runs `systemctl --user daemon-reload`,
  and runs `systemctl --user enable --now fronde.service`. With `--no-start`, it stops after
  `daemon-reload`. If the unit already exists with different content, it refuses unless `--force`
  is given; if the content is identical, it ensures the service is enabled.
- `uninstall` runs `systemctl --user disable --now fronde.service` (ignoring "not loaded" errors),
  removes the unit file, and runs `systemctl --user daemon-reload`. Configuration and data files
  are kept.
- `status` runs `systemctl --user status fronde.service --no-pager` and passes its exit code
  through.

If `systemctl` or a systemd user instance is not available, all three commands exit with 1 and
suggest running `fronde serve` under another supervisor.

## Call hub tools

Set `FRONDE_URL` to the hub base URL, for example `http://127.0.0.1:8484`.
Pass `--url <url>` after a command that connects to the hub to override the base URL.
The client adds `/mcp` to the base URL. Set `FRONDE_HUB_TOKEN` to the bearer token
for the caller. The hub uses the permissions of that token for each call. The client
requires HTTPS for remote hubs.

| Command | Output |
| --- | --- |
| `fronde search "<need>" [--limit N] [--json]` | Tool, service or operation name and a one-line description per match. The tool and operation limits are each 1 to 10 and default to 5. JSON output is an array of matches. |
| `fronde ls [prefix] [--json]` | A tree of tools grouped by the part of the name before the first underscore. For example, `fronde ls memory` shows the `memory` group. JSON output is an array of tool definitions and matching service entries with a `service` field. |
| `fronde describe <name> [--json]` | Tool signature and parameters, or a service operation with its gateway path and inputs. A question mark marks an optional tool parameter. JSON output gives the definition. |
| `fronde run <tool> [--json '<object>'] [--json-output]` | The tool result. Pass `--json -` to read arguments from standard input. Omit `--json` to pass an empty object. The client prints strings as text and other values as JSON. With `--json-output`, it also encodes strings as JSON. |
| `fronde accounts [--json]` | Subscription usage and live agent counts. Prints one line per account with its name, provider, default mark, quota windows, background availability, and counts of running agents, idle agents and queued turns. With `--json`, prints the array from [`accounts_list`](tools.md#subscription-accounts). This command requires the chat. |
| `fronde ask "<question>" [--choice A --choice B …] [--json]` | The answer and any note, or the status when there is no answer. Supply two to four distinct choices of 1 to 60 characters each after trimming spaces, or omit them to invite a typed answer. The person can type an answer in either case. JSON output gives the status and, when answered, the answer fields. This command requires the chat. |
| `fronde skill propose <directory>` | Proposes the directory's `SKILL.md` under the directory's name. The directory must contain only `SKILL.md`. The command prints the result as JSON. |
| `fronde memory propose <file> <text> [--old <text>]` | Proposes a memory addition. With `--old`, proposes an exact replacement. Use empty replacement text to remove a line. The command prints the result as JSON. |
| `fronde python-module` | The bundled Python module. Redirect standard output to a file named `fronde.py`. |

Pass `--timeout <seconds>` to `search`, `ls`, `describe`, `run` or `accounts` to change the maximum
wait for a hub call. The default is 300 seconds. The `ask` command uses the chat's wait
for an answer. Proposal commands return `pending` from a thread as soon as the card opens.
Outside clients wait up to ten minutes for the decision. The card stays open for seven days.

These commands print results to standard output. They exit with status 0 on success and
status 1 on failure. Tool errors and `next: <text>` hints go to standard error. Client
logging is off by default. Set `FRONDE_LOG` to enable it with a filter such as `info`.
Invalid command-line syntax exits with status 2. A declined, expired or cancelled question
returns its status with exit status 0.

See [Call tools from a script](../how-to/call-tools-from-a-script.md) for examples.

## `fronde exec`

```text
fronde exec [--url <url>] --in <folder> [--write] [--timeout <seconds>] -- <program> [args…]
```

Runs a program in a folder outside the thread's folders, once you approve it on a card. Use it
from a thread's shell: it needs the thread's token. The program is confined to the folder and
the thread's working folder (see
[Let the agent work in another folder](../how-to/let-the-agent-work-in-another-folder.md)).
No shell reads the arguments: use `sh -c` for a pipe or a variable.

| Option | Meaning |
| --- | --- |
| `--in <folder>` | The folder to run in, the program's working directory. A relative path starts from the current directory. |
| `--write` | Lets the program create, change and delete files in the folder. |
| `--timeout <seconds>` | Kills the program after this time: 1 to 3600, 600 by default. The wait for your answer, at most 10 minutes, does not count. |

The command prints the program's standard output and standard error on its own. Each stream
keeps its first 8 KiB and its last 24 KiB, with a note where bytes are cut. The command exits
with the program's status, 128 plus the signal number when a signal killed it, 124 when the time
ran out, and 125 when the end of the turn stopped it. A refusal, yours or Fronde's, prints an
error and exits with 1. An interrupt or a termination of `fronde exec` cancels the program.

## `fronde services`

The online commands use `FRONDE_URL` and `FRONDE_HUB_TOKEN` like the tool commands above.

```text
fronde services ls
fronde services add <name> --origin <origin> [--credential token|curl|none]
                    [--header <name>] [--policy read_only|lease|allow] [--bank]
                    [--expires <n>h|<n>d]
fronde services connect <service> --start <url> [--bank] [--device <identifier>]
fronde services export-cookies <service> [--expires <n>h|<n>d] [--device <identifier>]
fronde services schema <service> <host[:port]> <file> [--path <path>]
fronde services remove <name> [--config <file>]
fronde lease <service> --plan <file> --max <writes>
fronde journal <service> [--since <timestamp>]
```

- `services ls` lists the origins and gateway route for each service. It says when each
  stored credential and cookie export expires, that it expired, or that it is gone since a
  restart. `fronde ls services/` includes services and their tools.
- `services add` opens a setup card in the chat. The default card asks for a token. The
  default header is `Authorization: Bearer <token>`. With `--header`, Fronde sends the
  token as the selected header's value. With `--credential curl`, the card asks for the
  browser's Copy as cURL (bash) command. With `--credential none`, the card confirms the
  settings without collecting or removing a credential.
- `--expires` takes the same values as for [`fronde secret set`](#fronde-secret): a whole
  number of hours (`12h`) or days (`30d`), at most `3650d`. The card then selects this
  lifetime first, and the owner makes the choice. Without it, the card selects `Toujours` for
  a token and `30 jours` for a copied command or a cookie export. It is not allowed with
  `--credential none`. See [Credential lifetime](../explanation/services.md#credential-lifetime).
- `services connect` signs in to a service in the paired browser. See
  [Connect a service in the browser](../how-to/connect-a-service-in-the-browser.md).
- `services export-cookies` shows a card for the lifetime, then asks the extension to copy
  the cookies.
- `--bank` selects `read_only` unless you give an explicit policy. With neither option,
  a new service uses `lease` and an existing service keeps its policy.
- `services schema` reads an OpenAPI 3 document or a GraphQL introspection result in JSON.
  It replaces the searchable operations for the selected origin. See
  [Index service operations](../how-to/index-service-operations.md).
- `services remove` opens a confirmation card. On approval, Fronde removes the service,
  its origins, leases and credentials. It keeps the write journal. To remove a service
  while the node is stopped, specify `--config` with the node's configuration file.
  This form uses the local database and works without the master key.
- `lease` shows the plan file in the chat. Use UTF-8 text with at most 4000 characters
  and at most 300 characters per line. Only the calling thread can use the approved lease.
- `journal` prints one JSON record per line in journal entry order. `--since` uses an
  inclusive RFC 3339 timestamp with a time zone. `journal`, `services ls` and
  `services schema` also accept `--timeout`.

## `fronde schedule`

```text
fronde schedule [--url <url>] propose --title <title> --rule '<cron>' --task <task> [--provider <provider>] [--account <account>]
fronde schedule [--url <url>] ls
fronde schedule [--url <url>] remove <id>
```

These commands use the same connection settings as the other hub commands. Their
results are JSON. The proposal and removal commands wait for approval in the chat, for
up to ten minutes. The card closes if the command stops first.
Use the identifier from `ls` to remove a schedule. When `enabled` is false, the owner has
paused the schedule. Its `next_run` is null until the owner resumes it in settings.

See [Set up a recurring task](../how-to/set-up-a-recurring-task.md).

## Other options

`fronde --help` lists the commands, `fronde --version` prints the version.

## Browser

- `fronde services connect <service> --start <url>` opens a sign-in card. Add `--bank` for
  the read-only policy.
- `fronde services export-cookies <service>` asks the owner to approve offline access.
- `fronde browser requests [--tab <number>] [--after <sequence>] [--limit <count>]` reads
  the browser network record. Use `next` as the next `--after` value.
- Use `--device <identifier>` when several browsers are connected. Find the identifier
  on `/auth/browser`. See [Browser devices](browser-devices.md) for page tool examples.
