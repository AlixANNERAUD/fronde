# Data directory

The node keeps its state under `[data] dir`. The configuration, the master key and external
projects can live elsewhere. See [Back up and restore Fronde](#back-up-and-restore-fronde).

| Path | Holds |
| --- | --- |
| `memory/USER.md` | Who you are: one fact per line, capped by `user_limit`. |
| `memory/MEMORY.md` | Facts, preferences and decisions, capped by `memory_limit`. |
| `memory/journal/YYYY-MM-DD.md` | One file a day, one timed line per entry, append-only. |
| `memory/.git` | The memory's history, when `[memory] git = true`. |
| `fronde.db` | The database: one SQLite file, created at the first start and updated to the running version's schema at each start, all of an update or none of it. It holds the conversations, one thread each (see below), the component approvals you gave (see [Configuration](configuration.md#kind--component)), the folders where you always let an agent run commands (see [Let the agent work in another folder](../how-to/let-the-agent-work-in-another-folder.md)), the secrets you stored, encrypted (see [Store a secret](../how-to/store-a-secret.md)), the requests agents made to you, with who answered what and when (see [Requests and cards](../explanation/requests.md)), the memory's search index, rebuilt from the memory files at each start, and small values in a key-value table: each provider's model list (`provider/<id>`, `models`), the node's identifier for its links (`central`, `node_id`: a UUID made by the first `fronde link` or pairing), and each account's latest usage reading (`account/<name>`, `usage`: the subscription's windows, see [Usage and quotas](../explanation/subscriptions.md#usage-and-quotas); a reading an earlier version kept under `provider/<name>` is moved there at start, the later of the two kept when both exist, and removed when no account has that name), kept across restarts. Expired entries are deleted at start and every hour. |
| `fronde.db-wal`, `fronde.db-shm` | SQLite's write-ahead log and its index, beside the database while Fronde runs (`fronde check` does not create them when Fronde is not running). The log can hold changes not yet in `fronde.db`. Keep the files together when you [back up the node](#back-up-and-restore-fronde). |
| `master.key` | Only from an earlier version, which kept the master key here. Fronde moves it to its place beside the configuration (or to `[secrets] master_key`) at the next start or `fronde secret` command, and logs it. If both places hold a key and they differ, Fronde refuses to start: keep the one that opens the stored secrets (`fronde check` says) and move the other away. |
| `fronde.lock` | Locked by `fronde serve` while it runs, and by `fronde project`, `fronde secret rotate-key` and `move-key`, so that none of them runs beside another on this data directory; it holds the process id and command of the last one. The system releases the lock when the process ends, crash included; deleting the file while nothing runs is harmless. |
| `master-key.lock` | An empty file that two `fronde secret set` commands storing a first secret at once lock in turn, so that they make one master key. It holds nothing; deleting it while no command runs is harmless. |
| `skills/` | Shared skills, one `SKILL.md` per skill directory. The first approval initializes a Git repository if needed. Each approved change makes a commit. At each agent start Fronde copies the directories and regular files to the provider's skills directory. It skips `.git` and symbolic links. |
| `agent/` | The main thread's agent's working directory. It starts empty. |
| `attachments/<id>` | The [files sent with messages](../how-to/send-files.md), private (0600) in a private directory (0700). `<id>` is random: the file's name is only in `fronde.db`. Fronde deletes an upload that no message sent after 24 hours. |
| `agent-attachments/` and `threads/<id>/attachments/` | The files that the main thread's agent and thread `<id>`'s agent read by their path: `<file id>` with an extension, a second name of the file in `attachments/` (a hard link, or a copy where the file system has none). The agent can read them and cannot change them. |
| `sources/<name>/home/` | The named MCP command source's working directory, default `HOME` and `TMPDIR`. Created when the source starts. |
| `home/` | The main thread's agent's home (`HOME`): Claude's sign-in and settings (`.claude.json`, `.claude/`), its sessions' transcripts, and `tmp/`, its `TMPDIR`. Your own `~/.claude` is never used. See [Sign Fronde in to Claude](../how-to/sign-in-to-claude.md). |
| `threads/<id>/work/` | Thread `<id>`'s agent's working directory, for each ordinary thread except the main one. Fronde creates it private (0700) at the first start, or when it prepares a Git task. A team review or retry uses the original task's working directory. |
| `threads/<id>/home/` | Thread `<id>`'s agent's home, with its `tmp/`: its own Claude settings and transcripts, never another thread's. Fronde installs the thread's instructions and skills here at each agent start. |
| `accounts/<name>/codex/` | The Codex account `<name>`'s Codex home (`CODEX_HOME`), private (0700): its sign-in, `auth.json`, which Codex writes and refreshes, its sessions, and `config.toml`, which Fronde writes again at each agent start. Every thread on the account shares it. Fronde never reads `auth.json`. See [Connect a Codex account](../how-to/connect-a-codex-account.md). |
| `accounts/<name>/login/` | The staging home of the Codex CLI while it signs the account in (`fronde account login`, or the card in the chat), with its `CODEX_HOME` in `codex/`. Fronde makes it again, empty, for each sign-in, moves the new `auth.json` to `accounts/<name>/codex/` and removes it. No agent can write it. |
| `accounts/<name>/opencode/data/` | The data directory of the OpenCode account `<name>` (`XDG_DATA_HOME`), private (0700): OpenCode's sign-ins in `opencode/auth.json` (0600) and its session database. Every thread on the account shares it. |
| `accounts/<name>/opencode/threads/<id>/` | OpenCode's configuration, cache and state for thread `<id>` on the account. Fronde empties the configuration at each agent start. |
| `accounts/<name>/opencode/login/` | The staging directory of one OpenCode sign-in, which no agent can write. Fronde makes it again for each sign-in and removes it when the sign-in completes. |
| `accounts/<name>/login.lock` | Locked while the Codex, Antigravity or OpenCode account `<name>` signs in: a second sign-in of the account, in any process, is refused. It stays after the sign-in. |
| `accounts/<name>/gemini/` | The Antigravity account's private Gemini directory. It holds sessions, settings and `config/skills/`. Antigravity stores the credential at `antigravity-cli/antigravity-oauth-token`. Fronde checks for the file and does not read it. |
| `accounts/<name>/antigravity-sign-in-*/` | A private staging directory for one Antigravity sign-in. Fronde removes it when sign-in ends, or removes stale directories from a crashed sign-in when the next sign-in starts. |
| `threads/<id>.old-<time>/` | A leftover directory without a working folder, moved aside so the new thread starts clean. When `work` is present, Fronde keeps the whole directory in place and skips that thread number instead. |
| `reports/<id>.md` | Only from an earlier version: the Markdown reports that agents published. Fronde does not read, serve or delete them. Their titles are in the conversations, and their list is in `fronde.db` (`reports` in the key-value table). |

Earlier versions kept the memory's search index in `index.sqlite`: Fronde deletes it at start.

Each conversation is a thread: a row of the `threads` table (its title, who started it, its
parent if another thread started it, the id of its agent session, resumed after a restart when
the agent allows it, the subscription account picked for it, empty for the default,
when it was archived, whether it is pinned, until when it is snoozed, when it was settled and when
it was marked unread) and a stream of numbered entries, with the log id
pages use to notice a new conversation. The entries hold the messages, the cards, the tool calls
and the model's thinking (see
[What the log keeps of a turn](../explanation/security.md#what-the-log-keeps-of-a-turn)). The chat is thread 1, over the stream `conversation`.
The `peers` table holds the nodes that link to this node: each one's identifier, name,
platform, the SHA-256 digest of its token, when it was paired and when this node last saw its
connection. The `peer_pairing_codes` table holds the SHA-256 digest of each pairing code not used
yet, and when it expires.

A [Git task](../how-to/work-on-a-git-project.md) has a linked worktree in
`threads/<id>/work/checkout/`. The Git directory stays in the owner's repository.
The key-value table keeps the project by name in `git-projects` and the task binding
by thread number in `git-tasks`. Neither expires. A backup of the data directory alone
does not include the repository's history.

The main thread uses `agent/` and `home/`. Other threads use `threads/<id>/work/` and
`threads/<id>/home/`. A team review or retry has its own home and uses the workspace recorded
for the original task. The sandbox lets an agent read and write those two directories and no other
thread's, and on a Codex account that account's Codex home and no other account's. See
[Security](../explanation/security.md#threads).

The `attachments` table holds one row per file sent or waiting to be sent: its identifier, its
owner, the thread that its message belongs to (empty until a message sends it), its cleaned name,
media type, size, SHA-256 digest and upload time. The conversation's entries repeat the
identifier, name, type and size, never the bytes. Fronde deletes the files and rows of a thread
that is no longer in the database.

The `exec_approvals` table holds one row per folder that you approved for good (*Toujours pour
ce dossier*): the canonical path, whether commands may write there, and when you approved it. An
approval for one conversation stays in memory.

The `kv` scope `private-routines-v1` holds approved comparison versions under
the node owner's name. Each version has a random identifier, a number, a title,
two labels and a matching rule. The input lists and preview reports are not stored.
The node serves one owner; changing the owner's name does not transfer these versions.

The `schedules` table holds approved recurring tasks. Each row has an identifier, a
title, a task, a cron rule, a provider, an optional named account, creation and run
timestamps, and an enabled flag. Timestamps are stored in UTC. The last run time is
empty until the scheduler starts a run. Skips advance the next run time. A run's
`threads.started_by` value is `schedule:<id>`. Removing a schedule deletes its row.
Its previous threads and their logs remain.

In developer mode, [start a new thread](../how-to/use-threads.md#start-a-thread) by choosing
*New conversation* and sending the first message. Your existing conversations stay on the node.
[Simple mode](../how-to/use-simple-mode.md) shows the main conversation and hides this button.

Do not delete `fronde.db` or its companion files to start a conversation. The database holds
every thread's history, saved approvals, schedules and sealed secrets.

An earlier version kept web sign-ins in the table `tower_sessions`. Fronde no longer reads it,
and you can drop it.

## Back up and restore Fronde

Use a stopped copy to recover the same node or central. **Encrypt the backup yourself.**
Fronde seals stored secrets, not the whole database or the files beside it. Anyone with
`fronde.db` and the matching master key can open those secrets. Even without that key,
a backup can include working provider sign-ins.

A backup is not a portable conversation export. To share a conversation, copy only the
messages you reviewed. Leave out credentials, tool logs, attachments, account files and
databases. Check the message text for private data too.

To rehearse without touching your data, run `python3 .github/scripts/test_recovery.py`
from a Linux checkout with both binaries built in `target/release` and the Node.js version
in `mise.toml`. It restores a temporary node's memory file and sealed secret and a central's
local user. It also starts a disposable node on loopback, sends a test message with a file
and stops it before copying the data. A deliberately missing agent makes the turn fail
without calling a provider. The restored node must replay the same conversation and serve
the exact file bytes. This tests the procedure, not the contents of your backup.

### Before you stop

- **Each node:** locate `[data] dir` in its `fronde.toml`. Keep the whole data directory.
  `fronde.db` holds conversations, approvals, schedules, links and sealed secrets. Files hold
  memory, skills, attachments, workspaces and agent homes. Secrets held only in memory do not
  survive a stop.
- **Central:** locate `[data] dir` in `central.toml`. Its
  [central.db](central.md#centraldb) holds people, password hashes, paired
  nodes and token digests, not the conversations. Keep the configuration too: it includes
  any OpenID Connect mappings. A central backup cannot replace a node backup.
- **Outside those directories:** save configuration files, service settings and external
  folders, including the original repositories for [Git tasks](../how-to/work-on-a-git-project.md).
  Preserve the paths that worktrees refer to. The node's MCP token and web password
  come from files or environment variables, not from the database. Keep their sources
  private or provision replacements. Replacing either signs browsers out.

Record the Fronde version, a known thread and a central user. To check a sent file offline,
also keep its thread number (`1` for the main chat), the 32 lowercase hex digits at the
end of its download link (`/ws/attachments/<id>`) and the SHA-256 of the known-good file.
On Linux, `sha256sum -- /path/to/your/file` prints that digest first. Keep these records
privately, apart from the backup. Pause schedules and wait for active tasks to finish.

### Make the backup

SQLite can move changes from the `-wal` file into the database between copies.
`sqlite3 fronde.db ".backup /path/to/fronde.db"` makes a consistent copy of the database
alone, not of its attachments or other files. An older version can refuse to open a database
updated by a newer one. Restore with the original version.

1. Stop all writers, including desktop instances, services and administrative commands.
   Keep the nodes and central stopped together if you need their links to match.
2. Keep the node's **matching master key separately**, in protected storage. Check
   [where it lives](../how-to/store-a-secret.md#where-the-master-key-goes). A file is normally
   beside the configuration, but check for a custom path or a legacy key inside the
   data directory. Exclude the key from both the data and configuration copies. For a
   [keychain](../how-to/store-a-secret.md#back-up-a-key-kept-in-the-keychain), preserve the entry
   name too. A [systemd credential](../how-to/run-as-a-service.md#keep-the-master-key-in-a-systemd-credential)
   can be tied to the old machine. A copy of the `.cred` file alone is not enough.
   Keep the old key for snapshots made before a rotation.
3. Use your encrypted backup tool to copy each directory separately, including hidden
   files and any SQLite `-wal` and `-shm` files. Preserve permissions and links without
   following symlinks. Include the external files above under the same protection.
   Verify the backup with the tool before you rely on it.

With Compose, use the [node-data](../how-to/run-in-docker.md) and
[central-data](../how-to/set-up-a-central.md#use-docker-compose) volumes, not the containers.
Save the host configuration and access files too. Do not remove the volumes.

### Restore to a clean instance

1. Keep the original and the backup intact. Restore to **new, empty directories** on an
   isolated host with the same Fronde version. Block outside connections in both directions.
   Do not start a second live copy with the same node identity.
2. Restore the configuration and access files. Check paths, ownership and permissions
   (on Unix, private directories `0700`, secret files `0600`). Supply the matching key
   through the recorded backend. Verify that each configured data directory contains the
   expected database **before** running commands: a wrong path can create an empty database.
3. Run the relevant checks as the service user, with the restored configuration and its
   usual environment. For a systemd key, run the check under the same credential.

   ```sh
   # Node
   fronde check --config fronde.toml
   fronde secret list --config fronde.toml

   # Central
   fronde-central person list --config central.toml
   ```

   Compare the names with your records. A successful check alone does not prove that the
   history is complete: a raw copy of `fronde.db` can open without its WAL and miss committed
   changes. A list of secrets does not prove they open. If the key is missing or wrong, stop and
   check the backup date and backend. A new key cannot decrypt old secrets.
   See [lost keys](#lost-keys) only as a last resort.
   Central cannot show an old password. If necessary,
   [reset it](central.md#command-line) in a private terminal.

   If you recorded a sent file, [check its row and bytes offline](#check-one-sent-file-offline).
   **Stop here for an offline rehearsal.** Do not start the restored services.
4. **Before switching over**, keep the original stopped. An older backup may still have
   enabled schedules. At startup, each [overdue schedule](../explanation/scheduling.md)
   can run once. Blocking the network does not stop local work. If you cannot confirm
   schedules were paused in the snapshot, treat the first start as the cutover, not a test.
   Check what changed outside Fronde first: restoring a database does not undo remote actions.
5. When ready for work to run, start only the chosen instance, still isolated. Open the
   known conversation and attachment. Review users, links, approvals and schedules: the
   backup may predate a revocation. Check for work already done before retrying tasks or
   resuming schedules. Reconnect only the chosen instance and check its pairings. If a
   check fails, stop it and retry offline from a fresh copy.

### Check one sent file offline

On Linux, open a shell in the **restored node's data directory**, not the original or the
backup. Keep the node stopped. Use a fresh working copy on private storage, not links back to either:
even a read-only SQLite connection can create WAL sidecars. Replace the three example
values with the thread number, file ID and digest you recorded before the backup.

```sh
(
  export LC_ALL=C
  thread=7
  id=0123456789abcdef0123456789abcdef
  expected=replace_with_the_64_hex_digits_from_your_record
  case "$id$expected" in *[!0-9a-f]*) exit 1;; esac
  [ "${#id}" -eq 32 ] && [ "${#expected}" -eq 64 ] || exit 1
  file=attachments/$id
  for path in fronde.db fronde.db-wal fronde.db-shm fronde.db-journal attachments "$file"; do
    [ ! -L "$path" ] || exit 1
  done
  [ -f fronde.db ] && [ -f "$file" ] || exit 1
  row=$(sqlite3 -init /dev/null -batch -noheader -list -readonly -nofollow fronde.db \
    "SELECT thread_id, sha256 FROM attachments WHERE id='$id' AND thread_id IS NOT NULL;") || exit 1
  [ "$row" = "$thread|$expected" ] || exit 1
  printf '%s  %s\n' "$expected" "$file" | sha256sum --check --strict -
)
```

Only `attachments/<id>: OK` confirms that the saved row belongs to the expected thread
and that this file's bytes match. If it does not print that line, keep the node stopped
and check the snapshot and your record. A match does not verify the conversation history
or the other files, and it does not make a backup.

### Lost keys

Keep the original and the backup intact. While sealed secrets remain, the node cannot
start without the master key that matches the snapshot. Check the backup date and
[where the key was kept](../how-to/store-a-secret.md#where-the-master-key-goes).

**Before removing anything**, check whether this node ever used
[`fronde link`](command-line.md#fronde-link) to pair with a central or another node.
It seals the link token in the node's `fronde.db`, outside the `sources` and service scopes.
Even if `fronde secret list` prints `no stored secret` and the service list is empty, a sealed
link token may remain. Removing the link from `fronde.toml` does not delete the token.
Pairing again still requires the matching key while the token is sealed. If you cannot rule
out a sealed link token, **stop and find the key for this snapshot**.

Discarding credentials is a last resort. Proceed only if you know every sealed secret is in
the `sources` scope or a service scope and you can replace it. Work on a stopped copy with
its own configuration:

- List source credentials with `fronde secret list --config <file>`. Remove each one with
  `fronde secret remove <name> --config <file>`.
- For each service with sealed credentials, `fronde services remove <name> --config <file>`
  deletes the service, its credentials, origins and leases. It keeps the write journal.

Fronde clears the key check only when no sealed secret remains in any scope. If Fronde
still reports a missing or wrong master key, stop and find the matching key. Otherwise,
[store the source credentials](../how-to/store-a-secret.md) again before repeating the
[restore checks](#restore-to-a-clean-instance). Add the services back after the switch.

## Memory and agent homes

The memory files are plain Markdown: you can read and edit them by hand. An edit by hand is
indexed at the next start, and committed with the next change Fronde makes.

Fronde replaces `.fronde/fronde.py` in each thread's home at each agent start. It adds
`.fronde/` to the agent's `PYTHONPATH`.

The main thread's home is `home/` everywhere: natively, and in the container image, where `HOME` is
`/data/home` already. Its `~/.claude` (its sign-in and session files) lives with the rest of the
data.

## Services

`fronde.db` stores service names, write policies and connection methods in `services`.
`service_origins` stores the allowed origins and their API operation catalogues. The `secrets`
table holds the credentials kept for more than 24 hours, in separate service scopes, sealed with
the same master key as source credentials. A credential kept for 24 hours or less is in memory
only: the database has its expiry time, not its value, and a backup does not have it. See
[Credential lifetime](../explanation/services.md#credential-lifetime).

`service_leases` stores each thread's remaining writes and expiry for a service.
`service_journal` stores write records and capped body text. The journal is part of the node's
backup and can contain private service data. A backup of the database preserves the registered
services and their sealed credentials.

The database keeps paired browser device details and token digests. Exported browser
cookies use the sealed secret store for the service origin.
