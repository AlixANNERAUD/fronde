# Security model

Fronde holds your memory, your calendar and a signed-in Claude subscription. It is built for one
owner, at home or on a server they control.

## Secrets

Secrets never appear in the configuration file, in logs or in tool output. The file only names
where each one is: `{ file = "…" }` or `{ env = "…" }`. The configuration can then be committed,
shared or mounted read-only. `[agent] env` is written in plain text, so it is for settings only;
the Claude token is `[agent] oauth_token`, a secret like the others, which Fronde gives the agent
as `CLAUDE_CODE_OAUTH_TOKEN` (see [The agent's environment](#the-agents-environment)).

A secret file must be mode 0600 and owned by the user running Fronde; otherwise Fronde refuses to
read it. Setting `FRONDE_ALLOW_SHARED_SECRET_FILES=1` lifts the check for setups like Docker
secrets, where the runtime sets the file's mode and owner.

## Stored secrets

`fronde secret set` keeps a secret in `fronde.db`, encrypted, so that it needs no file of its own
(see [Store a secret](../how-to/store-a-secret.md)). Each value is sealed with
XChaCha20-Poly1305 under a master key of 256 bits and a random 24-byte nonce drawn for every
write. The seal also covers, without encrypting them, the row's format version, its scope, its
name, the canonical origin it is for and, when it has one, its expiry: a row edited (to extend its
life, for instance), or moved to another name or origin, fails to open instead of handing its
secret to another place. With the first secret, Fronde
stores a key check, a fixed text sealed with the same key under a label of its own, so that it
never passes for a secret: a wrong key is then reported as a wrong key, and Fronde never makes a
new key while secrets are stored, since it could not open them. The value is read from standard
input, never from the command line, where other users could see it in the process list, and
never from a terminal, which would echo it; a value given as an argument is refused without
being shown. Decrypted values are held in buffers zeroed when dropped, and no command, log or
tool output shows one.

There is one secret store, and the lifetime of a secret decides where it lives. A secret that
`user_secret` takes for 24 hours or less stays in memory only (see
[Secrets given in a card](#secrets-given-in-a-card)). A secret that lives longer, and every secret
stored by name, is sealed in the database. A secret stored by name is sealed even when it expires
within 24 hours, because another process reads it.

A [service credential](services.md#credential-lifetime) follows the same rule, because only the
running node reads it: 24 hours or less, in memory only; longer, or no end, sealed under a
scope of its service and origin. For one that is in memory, the database holds the expiry time
and no value. A new credential removes the earlier one from both places. Removing the service
does the same.

A sealed secret may expire (`fronde secret set --expires`, a card's 30-day choice). Fronde
never opens an expired secret, and does not list it: every lookup refuses it. It deletes the row
when it starts, once an hour, and when the store lists or loads its secrets. It keeps only the name and the expiry time, so that the
error can say that the secret expired. Deletion is a normal SQLite delete: the encrypted value may
stay in free pages of the database file until SQLite reuses them. A component that already runs
keeps the value that it read, also after the secret expires.

A stored secret is used only as a component's credential, `{ stored = "name" }` in
`[[sources.credentials]]`; the configuration refuses it anywhere else. For a component, rows are
read still sealed, and a value is opened only when a component that names it is prepared, just
before it loads, and only when the origin the secret was stored for is the credential's origin, both normalised. A
secret stored for one origin is never sent to another, even when the configuration names it for
one: the component is refused with the command that stores it for the right origin. The opened
value goes to the component's gate, which adds it to requests for that origin; the component
never sees it. The rows are read again each time a component starts, so a secret stored while
Fronde runs reaches a component waiting for it, which Fronde tries again until it is there.
Fronde checks the master key when it starts: a key that did not seal the stored secrets, no key
while some are stored, or a backend holding it that cannot be read, stops it.

The master key is one line, `fronde-key-v1:` followed by the key in base64url, the same in each
place it can be kept (`[secrets] backend`, see
[Configuration](../reference/configuration.md#secrets-1)):

- A **systemd credential**, `fronde-master-key`, encrypted by `systemd-creds` with a key of the
  machine (and its TPM when it has one) and decrypted by systemd, as the service starts, into its
  `$CREDENTIALS_DIRECTORY`, which lives in memory that is never swapped out and exists while the
  service runs. Fronde reads that file; it runs no `systemd-creds` and writes nothing there. On
  disk, only the encrypted credential exists.
- The **keychain** of the desktop session: Secret Service (spoken over D-Bus in Rust, with no
  libdbus and no OpenSSL), the macOS Keychain or the Windows Credential Manager. The keychain
  encrypts it at rest with the login password. Each call runs on a thread of its own, one at a
  time, under a 2-second limit: a keychain waiting on an unlock prompt fails the call with an
  error after 2 seconds, the next call waits for that one instead of opening another prompt, and
  Fronde exits without waiting for it, within 3 seconds.
- A **file** of mode 0600: `master.key` beside the configuration file, or the file
  `[secrets] master_key` names. It is kept out of the data directory on purpose. Fronde reads it
  only from a plain file it owns, never through a symbolic link. Earlier versions kept it in the
  data directory; Fronde moves it from there at the next start or `fronde secret` command, and
  stops if both places hold different keys.

The key never comes from an environment variable, which the processes Fronde starts may inherit
(an upstream MCP server's command does).

With `backend = "auto"`, the default, the first key goes to a systemd credential when the service
has one, since only an operator puts one there; else to the keychain; else, when there is no
keychain or it cannot be reached, to a file. A keychain that is there but locked, or that waits
on an unlock prompt, stops the first secret with an error that says to unlock it and try again:
unlocked later, it would hold no key while a file held one. The database records where the key
went, and for the keychain the entry's name, beside the key check, in the transaction that seals
the first secret, and Fronde uses that place alone from then on: a data directory moved elsewhere
still finds its keychain entry. This choice is sticky on purpose: a keychain that is locked at
boot must stop Fronde with what to do, not make it mint a key file whose key opens nothing, which
would strand every stored secret. Three rules back it: Fronde makes a key only when nothing is
sealed; two first secrets stored at once, by two commands, take turns on a lock file in the data
directory (`master-key.lock`), so that the keychain, which replaces an entry it writes, never ends
up holding another key than the one that sealed; and every write checks, inside its transaction,
that its key opens the key check.

`fronde secret rotate-key` replaces the key and `fronde secret move-key` moves it to another
backend, both only while Fronde is stopped: each locks `fronde.lock` in the data directory, which
`serve` holds while it runs, and says which process holds it. Neither can leave the stored
secrets without a key that opens them. A rotation first records in the database that it is under
way, then writes the new key to a second slot beside the current one (`master.key.next`, or the
keychain entry's name followed by `.next`) and reads it back, then seals every secret and the key
check again with the new key in one transaction, then replaces the current key with the new one
(the file atomically), and then empties the second slot and the record. Before that transaction
commits, the current key still opens the key check; after it, the second slot does. When Fronde
starts after an interrupted rotation, it keeps the key that opens the key check as the current one
and empties the second slot, with a warning in the log. A move copies the key to the new backend,
reads it back, checks it against the key check and records the new backend in one transaction,
and only then removes the key from the old backend: a crash leaves the key in one place or both,
with the record naming one that holds it. A move never replaces a different key it finds in the
new place.

What this protects against: a backup of the data directory, or a snapshot of the volume that
holds it, contains `fronde.db` but not the key, so it reveals no stored secret; and nothing in the
database's files, its write-ahead log included, holds a value in clear.

What it does not protect against: code running as Fronde's user. Against it, the three backends
give the same protection, which is none:

- it can read a key file;
- it can ask the unlocked keychain for the entry: on Linux, Secret Service has no access control
  per application, and any process of the session reads any unlocked item
  (`secret-tool lookup service fronde username master-key@…`);
- for a user service, it can read
  `$XDG_RUNTIME_DIR/credentials/fronde.service/fronde-master-key` while the service runs, and it
  can decrypt the `.cred` file itself with `systemd-creds --user decrypt`, since a credential
  encrypted with `--user` is bound to that user, not to the service.

The agent and the tools it runs are such code. Its sandbox (see
[Where the agent runs](#where-the-agent-runs)) keeps it from reading the key file, the data
directory and systemd's credentials directly, and it cannot open a Unix socket, so it cannot ask
the keychain over D-Bus, run `systemd-creds --user decrypt`, or have the user manager run
something for it (`systemd-run --user`) either. Any other process of your user can, and root can
read all three as well.

What each backend adds beyond the file:

- the systemd credential: its `.cred` file opens only on this machine, so a copy of it taken
  elsewhere is useless; the decrypted key lives in memory that is never swapped out; and it is
  there at boot, before anyone signs in;
- the keychain: the key is encrypted at rest under the login password, so a copy of the home
  directory holds only that encrypted form; it needs a desktop session that unlocked it.

With the file backend, treat a copy that holds both the key file and the data directory, such as a
backup of the whole home directory, as holding the secrets themselves.

## Secrets in memory

Fronde holds the secrets it resolves (the `/mcp` bearer token, upstream MCP
tokens and component credentials, stored ones included once opened) as `secrecy::SecretString`
values. They print as redacted with
`Debug` and their memory is zeroed when they are dropped. The plain value is read only at a few
places in the code, each listed in a test (`crates/server/tests/secrets.rs`): the checks of the
token's length and of the password, the constant-time compare of `/mcp` tokens (on SHA-256
digests, so the length does not leak either), the value of the sign-in cookie, made once from
the password at start (the password is then dropped), the derivation of its key from
`server.token`, the component gate, the
ACP header and the upstream MCP client.

A component's `Authorization` header is built by the gate for each request, marked sensitive (its
`Debug` prints `Sensitive`) and dropped with the request; between requests only the
`SecretString` is kept.

The master key is read when a component that names a stored secret starts, used to open that
secret and dropped (zeroed) once the component is prepared; nothing kept for the whole run holds
it. `fronde serve` also reads it once at start, to check it and to open every sealed secret, and
drops it.

Fronde keeps the values of the sealed secrets in memory for the whole run, so that it can keep
them out of the conversation log (see
[What the log keeps of a turn](#what-the-log-keeps-of-a-turn)). It forgets one when it removes
it or when it expires.

Some plain copies remain:

- An upstream MCP token is handed to the MCP client library as a `String`, which keeps it for the
  life of the connection.
- The `Authorization` header Fronde gives its agent for `/mcp` is a plain string in the ACP
  request, and the agent process holds the token. That token is the agent process's own, not
  `server.token`: it is made when the process starts, never written anywhere, and dies with the
  process (see [Threads](#threads)).
- A `{ env = "…" }` value stays in Fronde's environment. The agent never inherits it (see
  [The agent's environment](#the-agents-environment)). An upstream command receives a secret
  only if its `env` table refers to it.
- A sign-in form's body, and each `/mcp` request's `Authorization` header, are read into buffers
  that are freed but not zeroed. The parsed password is zeroed after the compare.
- A master key read from the keychain passes through libraries Fronde does not control, which
  free their copies without zeroing them: on Linux, the Secret Service client's buffers for the
  decrypted secret and zbus's D-Bus message buffers. An entry that is not text comes back as
  bytes inside keyring-core's `BadEncoding` error: Fronde zeroes the bytes it gets, not the copies
  made before.
- A secret typed in a card arrives in a WebSocket message whose bytes share the WebSocket
  library's read buffer, so Fronde cannot wipe them: they stay in memory until that buffer is
  reused. A message the browser split into fragments is put together in another buffer, and
  serde_json copies a string holding escapes into a scratch buffer while it parses; both are freed
  without being zeroed. The value parsed becomes a `SecretString` at once: that is the copy Fronde
  holds, and zeroes. A zeroizing allocator, which would zero every buffer as it is freed, is a
  possible future hardening. In the browser, the page reads the box only to send it and empties
  it once the secret went out, but the browser's own copies (the box's memory, the outgoing
  message) are its own.

## Secrets given in a card

`user_secret` asks for a secret on a card; see [Requests and cards](requests.md#secret-cards).
The value goes from the page to the store and nowhere else: not to the agent, which gets a
reference or a name; not to the conversation stream or any message the pages get; not to the
request's row, which keeps where it went; not to the log. Tests check each of these with known
values: the stream, the rows, every file of the data directory (`fronde.db`, its `-wal` and
`-shm`), the tool's result and the log captured at TRACE from every library, through Fronde's
own log filter. The WebSocket library writes every message it receives at TRACE, so that filter
drops every event whose target starts with `tungstenite` or `tokio_tungstenite`. It is a filter
of its own beside `RUST_LOG`'s directives, so no directive can turn those targets back on: not a
longer prefix (`tungstenite:=trace`), not a span (`[span]=trace`).

A secret kept **for this conversation** lives in Fronde's memory only: never on disk, gone at the
next restart. Its reference, `sr_` and 128 random bits, works for the whole conversation, not
only the turn that asked: in that conversation, for the asker that got it. The owner chooses on
the card: one use within one hour, or any number of uses for 24 hours. Every refusal gives the
same message, so a probe learns nothing. Expired ones are wiped at the next use of the store and
every hour, all of them when Fronde stops. Starting a new
conversation will forget that conversation's references (**planned**: nothing starts a new
conversation yet). `browser_type` can type one in a web page, see
[Secrets typed in a web page](#secrets-typed-in-a-web-page).

The asker is a thread's agent, in its own thread (see [Threads](#threads)), or an outside MCP
client by the name it gave in `clientInfo`.
Outside clients that give the same name share one asker, and so the references given to it: they
all hold `server.token`, and Fronde trusts them as one.

A secret **kept for an origin** is sealed like one stored with `fronde secret set`, and only you
can choose that, with the 30-day or permanent choice on the card. The agent proposes the name and
origin, and the card shows the origin. A name already
stored for another origin is refused: a card cannot move a stored secret to another origin. The
first secret kept this way makes the master key, as `fronde secret set` does, under the same
lock, and the closed card and the log say where, to be backed up.

The card's link button takes an `https://` address only, with no user name or password before
the host, and names the host it opens: the agent's text never becomes a link otherwise.

## Secrets typed in a web page

`browser_type` takes a `secret_ref` in place of `text`. The agent asks for the secret with the
origin of the page, and the card shows that origin on each choice. The rules:

- **Origin.** The secret is bound to that origin. The extension types it on no other origin. It
  checks the tab right before the value goes to the page. A reference asked without an origin
  cannot be typed.
- **Field.** Only an `<input type="password">` takes it. A screenshot shows what any other field
  holds.
- **Turn.** A thread's agent can use it only in a running turn that no sub-agent result and no
  background review started.
- **One use.** A single-use reference is used up when the command goes to the extension. It stays
  only when the extension answers that it typed nothing. A timeout, a lost connection or a call
  that the agent cancels uses it up.
- **Echoes.** The extension replaces the value with `{{fronde:secret}}` in every result that it
  sends to the node: addresses, titles, snapshots, the network record, downloaded files and
  gateway responses. It looks for the value as typed, percent-encoded, form-encoded, escaped for
  JSON or HTML, and with either kind of line break. It keeps the values in memory until the
  browser closes.

What this does **not** cover:

- The site gets the secret. The page's own JavaScript can read the field and send it anywhere.
- A value that the page transforms is not recognised: base64, a hash, another letter case, split
  parts, another character encoding, a compressed or binary file.
- A screenshot shows what the page draws. A page can draw the secret as text, for example behind a
  *show password* button.
- An agent that can click and read a page can ask it questions about an echoed value, for
  example with `browser_wait` and a `text`, or with a CSS selector.
- A secret of fewer than 4 characters is replaced like any other. The placeholders then show
  where its characters stand in ordinary text. It is not looked for in a binary file, where a few
  bytes turn up by chance.
- An agent with a command left running in the background can call `browser_type` during a later
  turn that you start in the same conversation. Fronde cannot tell that call from the agent's own.

Use a browser tool with a secret only on a site that you trust with it.

## Integrations set up from a card

`integrations_request_setup` lets an agent ask you to add a component shipped with this
build (see [Set up an integration from the chat](../how-to/set-up-an-integration-from-the-chat.md)).
What it may change is narrow:

- **Who writes.** The agent only names the component and suggests non-secret settings
  (`prefill`), each checked against the manifest's schema. Fronde's own process builds the card
  from the manifest, and writes `fronde.toml` only after you answered it, never from the
  agent's arguments, each value the agent suggested marked so on the card. Only you answer the
  card, which grants something lasting (`admin_only`). It is refused in a turn a sub-agent's
  result started (as a secret card and a lasting permission are), refused to a sub-agent
  whatever its turn, refused outside the caller's turn, and never offered to an outside MCP
  client; `search_tools` tells neither it nor a sub-agent of the integrations. Only the threads
  check the turn, so the tool is served only with them.
- **Secrets.** A password or token is typed in a secret field of that card. Such a field is
  accepted only in a card this tool builds: a request refuses one from `user_ask`, an elicitation
  or anyone else. The value goes from the page to the requests, then
  to the tool in memory, then to the sealed store: the request's row keeps the other answers only,
  and the value never reaches the agent, the conversation, a summary, a log or a `Debug` print.
  The entry names it as `{ stored = "…" }`, sealed for the origin it is sent to. No card, this
  setup's or `user_secret`'s, keeps, replaces or removes a provider account's sign-in token: a
  name an account's `{ stored = "…" }` token uses, or a secret for Claude's origin, is refused
  wherever a card would write it; only `fronde secret set` stores those.
- **Origins.** Where each secret goes follows from the URL settings, and the card says it. When
  the answer sends a secret or allows an origin the card did not show, a second card asks you
  to confirm, before anything is kept; so does ticking the toggle for local addresses
  (listing each origin it allows) and replacing a stored secret the card did not name. The toggle
  applies only to hosts that look local (loopback or private addresses, names without a dot,
  `.lan`, `.local`, `.home.arpa`): a public name is refused rather than allowed to resolve to the
  local network. A dry run of `prepare` checks the entry before any secret is sealed (allowed
  origins within the manifest's, a local address only when the toggle allows it, and only the
  files the build ships: neither hashes pinned in the entry nor an approval in the database
  stand in for them), and again with the stored secrets before anything is written. Two setups
  of one integration never store over each other (a lock per integration from the first secret
  stored to the entry added, which a cut call stops waiting for), a name stored meanwhile is not
  replaced unless the card announced it, and a call cut before the entry is written removes the
  secrets it stored under new names. An integration started from a setup runs until Fronde stops
  and is never offered nor started again meanwhile, even if its entry left the file.
- **The file.** Read again before any secret is kept and again before it is written: an entry of
  the same name added by hand meanwhile is refused, and the new text must pass every check of
  `config::load`, so that a setup never leaves a Fronde that cannot start. A file that does not
  load is reported to the agent without its content, which may hold a plain secret; the log
  names only its path and line. Edited with `toml_edit`, keeping comments and
  order, replaced atomically through `fronde-fs` with its own mode (never wider), never written
  through a link; a hard link is detached by the rename. A change between the read and the
  rename (inode, modification time, size) reads it again once, then refuses; an edit in place
  that keeps the size within the timestamps' precision goes unnoticed. When it cannot be
  written (Docker's read-only `/config`), Fronde shows the entry to paste instead, which holds
  only stored names. Keep the configuration out of the agent's reach as before: the sandbox does
  not let it write the file, and a read-only mount is still the stronger guard.
- **What it adds.** Only a component shipped with this build, whose files match the hashes the
  build approves, and that has no `[[sources]]` entry yet; anything else is refused.

## Core dumps and other processes

Zeroing on drop cannot help if a crash writes a core dump, which holds the whole address space, or
if another process reads Fronde's memory. On Linux, `fronde serve`, `fronde link`, the
`fronde secret` commands and `fronde-central` make themselves non-dumpable
(`PR_SET_DUMPABLE` 0) and set `RLIMIT_CORE` to 0 before they read secrets. The non-dumpable
setting also prevents processes of the same user from reading `/proc/<pid>/environ` or
`/proc/<pid>/mem` or attaching to Fronde with ptrace. Root or a process with `CAP_SYS_PTRACE`
can still do this. To debug a crash, set `FRONDE_ALLOW_CORE_DUMPS=1`. Fronde then leaves both
settings as they were. These settings apply only on Linux.

As belt and braces, disable core dumps outside Fronde too: `fronde service install` writes
`LimitCORE=0` in its systemd unit, and in Docker, run the container with `--ulimit core=0`
(`ulimits: { core: 0 }` in Compose). Elsewhere, `ulimit -c 0` before starting Fronde.

## Personal data on disk

Fronde creates its data directory and every directory inside it with mode 0700, and every file it
writes (memory, the database `fronde.db`, which holds the conversation, the agent's session id,
the stored secrets, its `-wal` and `-shm` files, temporary files, and the
master key beside the configuration) with mode 0600, whatever the umask. At start, a data
directory that group or others could enter is tightened to 0700 and a warning is logged. Other
users on the same machine cannot read your memory or conversation. Only stored secrets are
encrypted: see above, and below.

## Two doors

- **`/mcp`** needs a bearer token, compared in constant time: `server.token`, at least 32
  characters, for outside clients, or the random token of one of Fronde's agent processes, its
  own and its thread's (see [Threads](#threads)). Which one a call carries
  tells the hub who asks, so a card an outside client opens is labelled with that client's name,
  quoted and marked, as in *Question de « Codex » (client MCP)*, and is never mistaken for
  Fronde's own question. A client chooses its name, so the hub asks nothing for one named
  *Fronde* or *assistant*, one with a name over 40 characters, or one whose name holds a control
  character; a name is never what makes a caller one of Fronde's agents, only its token is. `/mcp` skips the `Host` check against DNS
  rebinding: a page that rebinds a name to Fronde still cannot send a token.
- **The chat** needs the password of `[web] password`. A wrong one is answered after a second.
  Nothing else limits the attempts: use a long password, above all when Fronde is reachable from
  the network. The password is read once at start and kept only as the value of the cookie (an
  HMAC, never a plain digest), which a change on the settings page replaces; a typed one is put through the same HMAC and compared in constant
  time, so neither its content nor its length leaks through timing. The forms take posts from
  Fronde's own pages only (`Origin`, over https when `secure_cookie` is on): another site can
  neither try passwords from its visitors' browsers nor sign you out.
- **The settings page** adds and removes accounts, deletes scheduled tasks, stores a Claude
  token and changes the password. It needs the same sign-in as the chat, and every change an
  `Origin` of Fronde's own pages. It asks no card: you are the one who acts. No agent tool does
  these changes. Fronde writes `fronde.toml` and the password file by atomic replacement, and
  refuses a password file that is a link. With `auth = "none"`, whoever reaches the chat can
  use the page too; it then offers no password change.
- **The chat without a password** (`[web] auth = "none"`) is accepted only on a loopback
  address. It trusts the whole machine: every user and every process on it can use the chat,
  answer permission cards and give secrets. That includes a command source and a compromised
  agent process, which reach the same port. The agent's own tools (web search and web fetch) open
  no WebSocket and post no form. Fronde answers only requests whose `Host` is `localhost` or a
  loopback address, so a web page that resolves its own name to your machine (DNS rebinding) gets
  nothing. A proxy or a port forward that rewrites `Host` removes that protection.

## Files sent with a message

Only the signed-in user can [send a file](../how-to/send-files.md), read one back or delete an
unsent file. An upload or deletion also needs an `Origin` that names the same host as `Host`.
Fronde writes an upload to disk as it arrives and stops at
`[web] attachment_size`. At most 50 uploads can wait to be sent. Their total size cannot exceed
10 times `[web] attachment_size`. Fronde checks both limits in the transaction that records the
upload. Fronde writes no more than 10 uploads at the same time. Their partial files can use as
much disk space as 10 full-size files. Fronde stops an upload if no data arrives for 60 seconds.
The page asks Fronde to delete an unsent upload when you remove it from the draft. Fronde
deletes any unsent upload that remains after 24 hours.

Fronde trusts neither the browser's name nor its type for a file. It decides the type from the
bytes. It cleans the name, shows it as text and never uses it as a path. A file that you open from
the chat runs nothing: only PNG, JPEG, GIF and WebP show in the page, every other file is a
download, SVG included, and each answer has `X-Content-Type-Options: nosniff` and a
`default-src 'none'` policy.

An agent reads the files of its own thread only, and cannot change them. A file's content is
[untrusted](#untrusted-content) as any other text from outside: the prompt says that names and
contents are data, which an agent may still fail to respect. Files are not encrypted on disk.

## The browser

The sign-in cookie is `HttpOnly` and `SameSite=Lax`, and `Secure` behind https. Its value is the
HMAC-SHA256 of the password under a key derived from `server.token`. Fronde stores no session.
Changing the password is thus how you sign every browser out, and so is changing `server.token`.
A change on the settings page does it at once and gives the browser that made it a new cookie.
The cookie is the same for every browser, and signing out only clears it from the one that signs
out: a copy of the value, taken from a browser, stays valid until the password or the token
changes. Someone who holds `server.token` and a copy of the cookie can test guesses of the
password offline: treat `server.token` as your credential, which it already is (it opens
`/mcp`). Fronde never logs the cookie. Fronde refuses a password that is `server.token`: an MCP
client holds the token, and could then sign in and answer cards.

Fronde checks one sign-in attempt at a time, and waits one second after a wrong password before
it checks another, even when the client hangs up. All clients together thus guess about once a
second. While someone guesses, your own attempt may be refused (« Trop d'essais, réessaie dans
une seconde. »): try again, or block them at your reverse proxy.

Pages cannot be framed by another site (`frame-ancestors 'none'`). Browsers do not apply the
same-origin policy to WebSockets, so `/ws` checks that the page's `Origin` matches the `Host` it
was sent to: another site cannot open your chat with your cookie. The sign-in and sign-out forms
check it too, and with `secure_cookie` the `Origin` must also be https, so a page served over
plain http under the same name is another site. This is why a reverse proxy must forward `Host`
as the browser sent it, port included.

## Agent text in the chat

The chat and the file viewer render the agent's text as Markdown. The text can carry content
from a web page or an e-mail, so the page limits what it can do:

- Raw HTML is dropped.
- Only an `http`, `https` or `mailto` address makes a link to the web. The path of a file in the
  thread's working folder opens that file in the viewer. Any other target shows as the text of the
  link.
- A link opens in a new tab, with `rel="noopener noreferrer"`. The host, or the e-mail address,
  shows after the text unless the text is the address itself.
- Text of the agent never loads an image from the web: the address could carry data to its
  server. The image shows as a link with its description and its host. A Markdown file in the
  viewer loads the images of the working folder from the node.
- A [formula](../reference/math.md) makes no link, image or HTML (KaTeX `trust` is off), and
  its sizes, macro expansions and length are bounded, so that it cannot freeze the page.
- A [Mermaid diagram](../reference/diagrams.md) runs only on request. The browser gives the
  bundled renderer a temporary, sandboxed frame with an opaque origin. Its policy permits only
  the page's nonced scripts, inline styles and local data images. The diagram arrives as text on
  a private channel. The page accepts only a size-limited PNG, never markup from that frame.
  It discards the frame after a reply, cancellation or a ten-second timeout.
- The [D2 preview](../reference/diagrams.md#simple-d2-branches) shows one starting name and
  up to 16 destinations as text. It runs no diagram engine, follows no links and loads no
  resources. Unsupported blocks stay as source.

Your own messages show as you typed them, but for their [quotes](../how-to/quote-a-reply.md). A
message that another thread or client wrote, such as a sub-agent's task, is rendered as Markdown.
Request cards show their text as it is.

## Files of a working folder

You can [browse each thread's working folder](../how-to/browse-thread-files.md). The agent writes
that folder, so the node trusts nothing in it:

- Only the signed-in owner reads it. A request that names the origin of another site is refused.
- A path with `..`, `.`, an empty part or a leading `/` is refused. The node resolves the other
  paths from an open directory with `cap-std`, which never leaves that directory, even when the
  agent changes the folder during the read. A symbolic link is followed only while it stays inside
  the folder. The working folder itself and the directories above it, below the data directory, are
  never reached through a link.
- The node serves regular files and directories only. It refuses a file with more than one name: a
  hard link could be a second name of a file elsewhere.
- Each file has `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'`
  and `Cross-Origin-Resource-Policy: same-origin`. The type comes from the bytes. Only PNG, JPEG,
  GIF, WebP and text are served inline. HTML and SVG are `text/plain`: the page shows their source
  and runs nothing.
- The page shows a file of at most 10 MiB. A larger one is a download.

## Review of a project checkout

[Turn review](../how-to/browse-thread-files.md#review-changes-by-turn) requires an authenticated
owner. A direct request needs the node's sign-in cookie; local `auth = "none"` does not grant
access. A relay checks the owner's session before it forwards a request. The central verifies
the owner's access to the selected node. A paired machine opens only from an authenticated
session of the accepting node, and its own origin needs a separate session cookie.
Both review requests name the log reported by that thread's WebSocket. A node checks the exact
log before it reads the review, so changing the central's selected node cannot show another
checkout's changes in an older tab.

On Linux, only a project binding in the database enables capture. The node opens the thread's
own `checkout` from the data directory, one directory at a time without following links. The device and inode
must match the binding, both before and after the prompt. Fronde runs no Git command in that
directory. It does not read the agent's `.git` pointer.

Each scan reads at most 4,096 entries, 32 directory levels, 16 MiB of source and 32 KiB of
`.gitignore` rules. It skips hidden names, common output folders, nested repositories, linked
and special files. It looks only at selected source and documentation names, including untracked
files, and honours local `.gitignore` exclusions. It does not read global Git rules. A change to
the ignore rules, a replaced checkout or a failed scan gives no comparison, not a list of
deletions.

For each changed file, the node checks its name and the whole text on both sides before making
hunks. It omits a file with a recognised held value, common credential markers, hidden characters,
non-UTF-8 text or more than 128 KiB. For example, it skips `passwd.txt` regardless of its
contents and omits the whole file if a database URL includes a password in either version.
These checks cannot identify all private data. Keep private files outside the project.
Only the resulting differences are stored in `fronde.db`, in plain
text like chat messages, not the two snapshots. Each of the 20 most recently finished
comparisons has at most 32 files, 1,000 patch lines and 128 KiB of JSON. Older comparisons
retain only an empty marker for their event number, so they cannot be restored by a replay.

## What the log keeps of a turn

The conversation log keeps each tool call: its title, its kind, the files it names, and, for a
command, the command line, the exit status and an excerpt of the output. It also keeps the model's
thinking when the agent sends it. The [chat shows them](../how-to/see-what-the-agent-did.md), and
they are on disk in `fronde.db` like the messages.

All of it comes from the agent. Before Fronde stores or shows what the agent says, and any card
that someone else asks, it replaces each secret that Fronde holds in:

- a tool call's title, command, file paths and output;
- the thinking and the agent's replies;
- a permission card: its title, its body, and the agent's words and identifier for each
  option. The card gives an option a neutral identifier when its own holds a secret, and the
  agent gets its own back;
- a form that the agent shows, such as an `AskUserQuestion` card, and the reason when Fronde
  refuses one. Fronde refuses a form with a secret in the name of a field. The agent gets back its
  own value for the option that you select;
- a card that a tool of the hub opens, such as `user_ask`, `user_secret` or an approval, and a
  form of an upstream MCP server. This includes the cards that an outside MCP client or an
  upstream server asks. The asker gets back its own label for each option that you select. Fronde
  removes the default value of a text field when it holds a secret;
- the agent's error messages, the end of its standard error included, which go to Fronde's own
  log.

| Secret | Replaced by | When Fronde reads it |
| --- | --- | --- |
| The hub token of the agent and the sign-in token of its account | `<hub token>`, `<sign-in token>` | When the agent starts |
| The API keys of an OpenCode account and the password of its agent's server | `<secret>` | When the agent starts |
| Secrets that the configuration names with `{ file = "…" }` or `{ env = "…" }`, the master key's included | `<secret>` | When Fronde starts |
| Secrets held in memory: typed in a card, or a service's credential kept for 24 hours or less | `<secret>` | At each message from the agent, and at each card |
| Secrets sealed in `fronde.db`: `fronde secret set`, cards, service credentials and browser cookies, provider and link tokens | `<secret>` | When Fronde starts, then at each one that Fronde stores or removes while it runs, and at its expiry |

- The tokens, API keys and password of an agent are replaced in what its own thread asks. A card
  of an outside MCP client or of an upstream server loses the other secrets of the table.
- A value shorter than 6 characters stays: replacing it would wipe ordinary words.
- Every occurrence of a value is replaced, also where it is not used as a secret. For example,
  a password that is an ordinary word is replaced everywhere.
- A literal value in the configuration, such as one of `[agent] env`, stays: secrets never
  appear there.
- Inside a service's credential, Fronde also recognises each header value, the token after
  `Bearer`, `Basic` or `token`, and each cookie value. It leaves the `Host`, `Origin`,
  `Referer` and `X-Requested-With` headers.
- For a value in ASCII, Fronde also recognises two encoded forms of 8 characters or more. The
  first is standard Base64:
  - of the value alone, with or without padding, on one line or on lines of 76 characters. So the
    output of `echo "$TOKEN" | base64` is replaced, but for a few characters that stand for the
    line break;
  - of a longer text that holds the value, at any position, such as `user:password`. Fronde
    replaces the characters that only the value gives. A character at each end, which also
    encodes the text around the value, can stay.
- The second encoded form is URL encoding with uppercase hexadecimal digits, where only letters,
  digits and `-._~` stay as they are.
- A single-use secret that a command consumed, or a secret removed during a turn, stays
  replaced until the end of that turn.

A reply and the thinking arrive in parts. Fronde keeps back the end of a part that can be the
start of a secret, until the next part of the same text or the end of the turn. So a secret that
two parts share does not show. The last characters before a tool call can thus show after it.

Fronde refuses a request instead when it cannot remove the secret:

- a card with a secret in the name of a field, in an address or in an origin, or in the name
  under which `user_secret` offers to keep a secret;
- any card of an MCP client or of an upstream server whose name holds a secret, since the name is
  stored with the card;
- a proposal for memory or a skill when its text, or the file that it changes, holds a secret.
  Remove the secret from the file yourself, since the agent cannot;
- a new schedule or a new service when a text that your approval saves holds a secret: the title,
  the task and the rule, or the name, the origin and the header;
- a [command in an approved folder](#a-command-in-an-approved-folder) when its folder, program or
  arguments hold a secret.

Fronde recognises these copies only. The following stays in clear:

- a secret that Fronde never held, such as a password that the agent read from a file, or the
  sign-in files that Codex, Antigravity and OpenCode keep for themselves;
- any other encoded, cut or reworded copy of a secret. Examples are hexadecimal and the URL-safe
  Base64 alphabet;
- the Base64 form of a longer text when it is broken into lines, as `env | base64` prints it,
  unless the value starts the text;
- the Base64 form of a value of 6 characters at some positions in a longer text, where only 7
  characters come from the value alone;
- a secret that another process stores while Fronde runs, such as with `fronde secret set`.
  Fronde does not open the master key again for it, and replaces it from its next start;
- a new value of a `{ file = "…" }` secret that changes while Fronde runs, unless the agent
  gets it at its start;
- your messages, your answers to cards, your late answers and the results of sub-agents: Fronde
  stores them as they are. The result of a sub-agent holds what the log of its thread holds;
- what an agent writes through a tool of the hub without a card, such as a memory entry, or the
  task and the messages that it gives to a sub-agent.

Then Fronde shows hidden characters as `�` in cards and in what the log keeps of tool calls
and thinking, removes the terminal's colour codes from output, and cuts each text to its cap. The
agent reads only what its sandbox allows (see below). Keep secrets that Fronde does not hold out
of the files that the agent can read. Fronde never sends the thinking or a tool call's detail to
another agent.

## The agent

Fronde allows Claude Code's shell, file, search, web, task list and skill tools, and the hub's
tools, without a permission card. Claude Code's `Agent` tool is off. The agent delegates through
`threads_start`. `AskUserQuestion` opens a form card.

The session system prompt carries the persona. At each start, Fronde writes `USER.md`,
`MEMORY.md` and a sentence about the shell client to `.claude/CLAUDE.md` in the thread's home.
Claude Code loads this file and `.claude/skills/` from the thread's home. Outside MCP clients
still receive the core memory in the hub's instructions.

Fronde replaces the home copy of `.claude/skills/` with a copy of `<data>/skills/` when present.
To keep an edit to a skill, propose it and approve it on a card. Fronde also deletes
`.claude/settings.json` and `.claude/settings.local.json` at each start so settings the agent
writes do not persist across restarts.

Fronde refuses to use a symbolic link in place of `.claude`. A process the agent left running
could replace that directory with a link between the check and the writes.

Shell calls through `fronde` and the Python module use the process's thread token. The Linux
sandbox grants read and execute access to the `fronde` executable itself.

A Codex agent keeps Codex's own shell and file tools too. Fronde opens its session in the
adapter's `agent-full-access` mode: Codex's sandbox is off and Codex asks no approval. Codex's
sandbox nested in Fronde's confinement needs what the confinement denies (a terminal, namespaces),
and Fronde's confinement already bounds what the agent reaches; capability comes before security
here (see [decision 0005](decisions/0005-priorities.md)). Its form questions still open cards.
Its permission options are not read yet: a card on a Codex thread offers no lasting option.

An OpenCode agent keeps OpenCode's shell, file, search and web tools. Fronde's configuration
denies its native sub-agent tool (`task`) and lets it read outside its working directory without a
card, since Fronde's sandbox bounds what it reaches. Fronde opens its session in the `build`
mode. A card offers *allow once* and *reject*: the reach of OpenCode's *always* is not read.
Fronde turns off the configuration files of the working directory (an `opencode.json` there could
add servers or plugins), outside plugins, Claude Code's files, sharing, updates and downloads of
language servers. The agent's configuration and cache are its thread's own, so one thread cannot
plant a program that another thread of the account runs from them.

Antigravity uses Fronde's sandbox on Linux. Inside it, Antigravity skips tool permission
prompts. Outside it, Fronde leaves Antigravity's permission prompts on. Fronde installs
a provider hook that returns a denial for native delegation, workflow and scheduling tools.
Antigravity can write `config/hooks.json` and `antigravity-cli/settings.json` (which sets
`useG1Credits` to `false`) inside its Gemini directory during a session. Fronde rewrites
both files only at the next agent start, so they are guidance, not a security boundary.

On Linux, Fronde removes `rules`, `plugins` and `agents` and writes `settings.json`,
`hooks.json` and `mcp_config.json` through directory descriptors without following symbolic
links, so only skill copying and permission tightening across the Gemini directory use paths.
A process on the same account can redirect skill copying or permission changes outside
the Gemini directory by replacing a checked directory with a symbolic link.

Fronde sets the required permission mode when it opens or resumes a session. If the adapter
cannot set the mode, Fronde reports the failure and sends no prompt. Tool calls that still ask
for permission open a card in the chat (see [Requests and cards](requests.md#permission-cards)).
Only a turn your message started can offer a lasting permission. Fronde offers it only for an
allow rule limited to the tool at hand. A permission card can keep the current mode or refuse a
mode change. A card left unanswered refuses after 30 minutes. **Stop** and the end of the turn
cancel the card. Fronde rejects requests that arrive after their turn.

Fronde replaces hidden characters in card text, such as control or zero-width characters, and
shows a notice. Cards display characters from left to right to preserve the order of command
arguments. When text exceeds the card limit, the card keeps its beginning and end.
**Toujours autoriser** lasts for the current agent process.

### The agent's environment

Fronde does not start the agent directly: it starts its own binary as `fronde __confine`, which
prepares the process and then replaces itself with the agent, keeping the same process, pipes and
process group. The agent does not inherit Fronde's environment. It keeps only an allow list:
`PATH`, the locale and `TZ`, the proxy and CA certificate variables, and the names `[agent] env`
sets (no `CLAUDE_*`, and never `CLAUDE_CONFIG_DIR`, which would give every thread one sign-in). It never inherits a variable that decides how it signs in:
`CLAUDE_CODE_OAUTH_TOKEN`, `ANTHROPIC_*` (an API key, another address for the API),
`CLAUDE_CODE_USE_*` (another cloud) and `AWS_BEARER_TOKEN_BEDROCK`; its token is only the one
Fronde gives it, its account's. Fronde sets `HOME` to the agent's
own home, its thread's (`<data>/home` for the main thread, `<data>/threads/<id>/home` for another),
and `TMPDIR` to that home's `tmp`. Every other variable is dropped,
among them `XDG_*` and `DBUS_*`, which point at your session's directories and buses,
`CREDENTIALS_DIRECTORY`, where systemd puts the service's credentials, `SSH_AUTH_SOCK`, and every
`{ env = "…" }` secret's variable, even one whose name the allow list matches. The helper reads
the values from its environment; its command line, which any user can read, carries names and
paths only.

Fronde sets `FRONDE_URL` to the node's loopback address, adds the directory with
`fronde.py` to the start of `PYTHONPATH`, and adds the executable's directory to the end of
`PATH`.

No agent inherits an `OPENCODE_*` variable, which would change what OpenCode runs. An OpenCode
agent also gets, from Fronde, the `XDG_*` variables that point at its account's data directory and
at its thread's configuration, cache and state, and `OPENCODE_CONFIG_CONTENT`, which holds no
secret.

On a Codex account the agent never inherits Codex's sign-in variables either: `OPENAI_*` (an API
key, another address), `CODEX_*` and the adapter's `DEFAULT_AUTH_REQUEST`, `MODEL_PROVIDER` and
`APP_SERVER_LOGS`. Fronde sets `CODEX_HOME` to the account's Codex home, `NO_BROWSER=1` and
`INITIAL_AGENT_MODE`.

Besides the API keys of an OpenCode account, each in the variable of its model provider, and the
password of OpenCode's own server, two secrets reach the agent through its environment:

- its account's token (see [`[accounts.<name>]`](../reference/configuration.md#accountsname)),
  its Claude sign-in, as `CLAUDE_CODE_OAUTH_TOKEN`, read again at each start. A Codex account has
  no token in the environment: see below;
- the token it calls the hub's `/mcp` with, as `FRONDE_HUB_TOKEN`: its own, made for this agent
  process (see [Threads](#threads)). The ACP adapter hands the session's MCP servers to Claude
  Code on its command line, which every user of the machine can read in `/proc`, so the header
  Fronde sends holds only `Bearer ${FRONDE_HUB_TOKEN}`, which Claude Code expands from its
  environment. A Codex session declares no MCP server: the account's `config.toml` declares the
  hub with `bearer_token_env_var = "FRONDE_HUB_TOKEN"`, so that Codex reads the token from its
  environment and the token never travels in an ACP message. OpenCode declares the hub in its
  configuration as `Bearer {env:FRONDE_HUB_TOKEN}`, which it expands from its environment.
  Antigravity receives a literal bearer
  token in the ACP session's MCP declaration because it sends the header as given.
  Fronde replaces the full literal hub token with `<hub token>` in agent errors. The error of a
  failed agent process carries the last 64 KiB of its standard error: if that limit cuts through
  the token, the end of the token stays in the error.

An OpenCode agent reads and writes its account's data directory,
`<data>/accounts/<name>/opencode/data`, and no other account's. OpenCode keeps there the sign-ins
that it ran, in `auth.json` (mode 0600), and its session database. The API keys of the account are
never written there: they reach OpenCode in its environment. The agent can read both. Every thread
on the account shares that directory, so a thread can change what the others read from it. Each
thread also has `<data>/accounts/<name>/opencode/threads/<thread>`, for OpenCode's configuration,
cache and state.

A sign-in runs outside the sandbox, in `<data>/accounts/<name>/opencode/login`, which Fronde makes
again, empty, for each sign-in, and which no agent can write. When it completes, Fronde reads the
new `auth.json` and adds its sign-ins to the account's one. It opens the account's file through
directory descriptors without following symbolic links, so a link that an agent planted there
leads nowhere. Fronde keeps only the sign-ins it offers, none of them a Claude subscription, and
refuses a Claude subscription token as an API key.

OpenCode serves its HTTP API on a loopback port, which any user of the machine can reach. Fronde
sets a new password for it at each start. The agent knows that password: through that API, its
shell can drive its own OpenCode, such as answer its own permission requests. A permission card of
an OpenCode thread is therefore oversight for you, not a control against the agent. Landlock and
seccomp are the boundary: they still bound what it reaches.

Antigravity reads and writes its account's Gemini directory. The credential carries the Google
`cloud-platform` scope, and the account's processes can read it. Fronde uses a fresh directory
for sign-in and moves the credential into the account only after successful sign-in.

A Codex agent reads and writes its account's Codex home, `<data>/accounts/<name>/codex`, and no
other account's: Codex refreshes the sign-in it keeps there, `auth.json`, and replaces the file
to do so. The agent can therefore read its own account's ChatGPT sign-in. Keeping that file out
of the agent's reach would need a broker that refreshes the sign-in for it, a mechanism for
security alone, which [decision 0005](decisions/0005-priorities.md) rules out. Every thread on
the account shares that home, its sessions included. Fronde never reads `auth.json`.

At each start of an agent on the account, Fronde deletes `AGENTS.md`, `AGENTS.override.md` and
`.env` from that Codex home and writes `config.toml` again. Codex reads the first two as
instructions and loads `.env` into its own environment, for every thread on the account: without
this, one thread could pass instructions or variables, such as a proxy, to the next.

The sign-in runs outside the sandbox, as Fronde's own process, so it never runs in a home an agent
can write. In the account's Codex home, an agent could plant a `.env` whose `HTTPS_PROXY` receives
the login's connections, or a link at `auth.json` or at the login's log file that the login
follows when it writes. Fronde runs `codex login --device-auth` in a staging home instead:
`<data>/accounts/<name>/login`, with its `CODEX_HOME` at `login/codex`, which no agent can write.
Fronde makes it again, empty, for each sign-in, and writes only its own `config.toml` there. When
the sign-in completes, Fronde checks that `accounts`, the account's directory and its Codex home
are directories, not links, and renames the new `auth.json` over the account's: a rename replaces
a link at its target and never follows it. One sign-in of an account runs at a time, in every
process: the lock file `<data>/accounts/<name>/login.lock`, which no agent can write, refuses a
second one, since each sign-in makes the staging home again. The login's environment is built as
an agent's: `PATH`, the locale, the time zone, and the proxy and certificate variables, from
`[agent] env` else Fronde's environment, never an `{ env = "…" }` secret's variable (see [Connect a Codex account](../how-to/connect-a-codex-account.md)).

The shell can read both `CLAUDE_CODE_OAUTH_TOKEN` and `FRONDE_HUB_TOKEN`, a Codex agent's shell
can read `auth.json`, and an OpenCode agent's shell can read its account's API keys and sign-ins. Text that steers the agent can cause it to read these tokens and send
them out through its web tools.

The agent has its own home rather than yours, so that it never reads or writes your
`~/.claude`: a hook it wrote there would run in your own terminal. For the same reason, never run
`claude` yourself with `HOME` set to the agent's home, not even to sign it in: the agent can
write that home, and a hook, an `apiKeyHelper` or a `statusLine` it put in
`.claude/settings.json`, or an MCP server it added to `.claude.json`, would run with your rights,
outside its sandbox. The agent signs in with a token instead, which you make with
`claude setup-token` in your own home (see
[Sign Fronde in to Claude](../how-to/sign-in-to-claude.md)). The helper also
raises the agent's OOM score to the maximum and lowers its priority, so that the kernel kills the
agent first when memory runs out, and Fronde comes first for the CPU, and turns its core dumps
off.

### Threads

Each conversation is a thread, and each thread's agent is a process of its own, started on the
thread's first message, with its own directories, its own sandbox and its own hub identity:

- **Directories.** The main thread's agent works in `<data>/agent` with `<data>/home` as its home,
  as before threads; thread `<id>`'s in `<data>/threads/<id>/work` and `<data>/threads/<id>/home`,
  created private (0700) when its agent first starts. Its sandbox grants it these two and no
  other thread's: one thread's agent cannot read another's files, nor its Claude transcripts
  (`home/.claude/projects/`), nor list or write them. A symbolic link it makes to a sibling's
  file leads to a path the sandbox refuses, and it cannot make a hard link to one: Landlock
  refuses to link a file from where the agent has no rights. Each directory is checked against
  the protected paths, as every grant is, each time an agent starts. A thread's id is never
  reused with an earlier thread's files. After a restore or an interrupted setup, Fronde skips
  numbers with an existing `threads/<id>/work` so that a linked Git worktree keeps its path.
  It moves a leftover directory without `work` to `threads/<id>.old-<time>` before reuse.
- **Isolation needs the sandbox.** With `[agent] sandbox = false`, every agent runs as your user
  with nothing between them: one thread's agent can read another's files and its
  `/proc/<pid>/environ`, which holds that agent's `FRONDE_HUB_TOKEN`, and so act as that thread.
  On a kernel with Landlock below ABI 6 (before Linux 6.12), the sandbox cannot scope signals:
  an agent can signal another (stop or kill a sibling), as it can Fronde itself; the start log's
  `agent sandbox:` line says which ABI applies.
- **Sign-in.** A thread other than the main one has a fresh home, without a `/login` in it: the
  owner's account's token (`[accounts]`, or the legacy `[agent] oauth_token` or
  `CLAUDE_CODE_OAUTH_TOKEN` read from Fronde's environment) signs every thread in.
- **Token.** Each start of an agent process gets a new hub token, 256 random bits, only in
  memory and in that process's environment, never on a command line or in the log. The hub's
  gate knows the thread by this token and by nothing else: no argument, header, `clientInfo`
  name or `_meta` field can name a thread, and a call carrying another thread's id is still its
  own thread's. Fronde keeps only each token's SHA-256 digest, once the token is in the starting
  process's environment, and compares it with every live one in constant time, as it compares
  `server.token`; the time a lookup takes tells only how many agents run. The token is revoked
  when Fronde lets the process go: a turn that failed, Fronde stopping it (idle, or to make room
  for another thread's), the thread being archived (its running turn cancelled, the token refused
  at once), its connection ending (the process exited or crashed), or Fronde stopping. After that,
  `/mcp` answers 401 to it, even within an MCP session opened before. An MCP session is also tied
  to the token that opened it: another valid token, `server.token` included, gets 403 in it.
- **Which token reaches which agent.** A thread runs on one account: the one picked for it,
  stored in its row, or the default of the thread's provider. The `account` argument of
  `threads_start` selects a configured account of the sub-agent's provider. Fronde applies
  the reserve and daily limits to the account that will run the sub-agent. If the caller
  omits the account, the sub-agent inherits its parent's pick on the same provider. A root account switch moves the full tree and requires
  all turns in the tree to finish first. A wake turn runs on its parent's account. The account is
  resolved again at each start, before anything starts: when there is no account for the
  provider, or the account's stored token is not stored yet, no
  hub token is made, no process starts, the thread says why and the turn fails. A legacy Claude
  account can start signed out. Codex, Antigravity and OpenCode use the credential files described
  above.
  The agent never inherits a sign-in variable from Fronde's environment. Fronde sets
  `CLAUDE_CODE_OAUTH_TOKEN` from the account it selected. See
  [The agent's environment](#the-agents-environment). Usage readings, the reserve and the daily counts of
  sub-agents are kept per account; a reading from an agent without an account is kept nowhere.
  Each thread has its own home and working directory. Codex, Antigravity and OpenCode threads on
  the same account also share its account directory.
- **Unconfined agents.** `[agent] sandbox = false` is refused with a second account: an
  unconfined agent signed in with one could read the other's token.
- **Unknown askers.** A request whose stored asker this version does not know (neither a thread,
  an outside client nor a server, nor the `assistant` of rows from before threads) is never read
  as a thread's: Fronde cancels it at start, and it can never be answered or own a secret.
- **What it asks.** A thread's cards appear in that thread's stream, and a secret given in one of
  them "for this conversation" can be used only by that thread's agent, in that thread: another
  thread's agent, or an outside client, gets the same refusal as for an unknown reference.
- **Sub-agents.** A thread's agent starts and drives sub-agents with the `threads_*` tools (see
  [Threads and sub-agents](threads.md)), always as the thread its token names. It reaches only
  the threads it started, and theirs: one rule, checked by the threads for every call, walks the
  target's parents up to the caller. Any other thread, the caller's own parent and siblings
  among them, gets the same error as a thread that does not exist, so a call learns nothing of
  the threads it may not reach. A sub-agent starts with only its task, in a new session and its
  own directories, so it reads neither its parent's conversation nor its files, and its
  parent's secrets "for this conversation" are refused in its thread. A sub-agent cannot start or
  drive sub-agents of its own (`[threads] max_depth`, 1): the hub does not offer it
  `threads_start` and `threads_send`, and the threads refuse them, through `use_tool` too. A thread's token lives while its agent idles,
  and every process the agent starts inherits it: the tools that act (`threads_start`,
  `threads_send`, `threads_read`, `threads_cancel`, `threads_organize`) work only while the thread
  is in a turn, and a wait ends with the turn. Since a misled agent spends the subscription's quota in the
  background, `[threads]` bounds it: by default 3 sub-agents of a thread in a turn at once, 30
  started and 100 turns of sub-agents a day by all threads, 30 minutes per sub-agent turn or
  woken turn, 10 woken turns in a row without a message of the owner's (and 200 kept per thread,
  against clutter); within those bounds a misled agent still spends quota, and a quota-based
  budget is planned.
  An outside MCP client, which holds
  `server.token`, gets no `threads_*` tool and is refused them. What a sub-agent writes reaches
  its parent capped, with hidden characters shown as U+FFFD and marked as data, not
  instructions: a page the sub-agent read cannot pass for its parent's instructions unseen,
  though the parent's model still reads it, as it reads any tool result.
- **Wakes.** A sub-agent's result wakes its parent in a turn the owner did not start, from text
  the sub-agent may have read anywhere: an injection's way into a thread that holds more than
  the sub-agent. Such a turn names its sub-agent on every card it shows, offers no lasting
  ("always") permission option, runs on an agent process that holds none (Fronde restarts the
  agent first if the running process showed a card offering one, whatever the answer, marked
  when the card is shown so that an answer read late is never missed), and may not ask for a
  secret. The sub-agent turns it starts or sends get the same
  limits, their agents restarted the same way. It may start and resend sub-agents, whose results
  wake the thread again; `wakes_without_owner` ends such a chain, holding the next results for
  the owner's message, and the owner's Stop holds those waiting too. Past the owner's reserve of
  the subscription (`[threads] reserve`), read from Fronde's own usage readings, no sub-agent
  starts or gets a message and every result is held the same way. Archiving a thread retires every thread under
  it: each agent's token is revoked at once, and nothing under it is woken or delegates again;
  an archive and a sub-agent's start or message are serialised, so one never slips past the
  other.
- **Limits.** Each agent process has its own systemd scope, named after its thread
  (`fronde-agent-<hash>-t<id>-…`), with the limits of `[agent.limits]`; starting or stopping one
  never stops another. At most `[threads] max_running` run at once, and `fronde-agents.slice`
  caps their memory together (`[agent.limits] total_memory`); see
  [Architecture](architecture.md#threads).

### Where the agent runs

Before it starts the agent, the helper confines itself with Landlock, a Linux security module
that any user can apply to their own processes, and then with a seccomp filter, which refuses
some system calls. The agent and every process it starts inherit both and cannot lift them. No
external program, no root and no user namespace are needed, so it works the same natively and
in Docker.

The agent may:

- read and run files under the system's directories (`/usr`, `/bin`, `/sbin`, `/lib`, `/lib32`,
  `/lib64`, `/etc`, `/proc`, `/sys`), each directory on its `PATH`, the adapter's install
  (for the Claude and Codex npm adapters and OpenCode, the topmost `node_modules` above the program, or else its directory;
  for a native program, its directory), and `[agent] read`;
- read `/dev/zero`, `/dev/random` and `/dev/urandom`, and write `/dev/null` and `/dev/full`: no
  other device, so no terminal (`/dev/tty`, `/dev/pts`) and no shared memory (`/dev/shm`);
- read the [files sent to its thread](#files-sent-with-a-message): `<data>/agent-attachments`
  for the main thread, `<data>/threads/<id>/attachments` for another thread;
- read, write, create and remove files in its assigned working directory and home:
  `<data>/agent` and `<data>/home` for the main thread, and `<data>/threads/<id>/work`
  and `<data>/threads/<id>/home` for another thread. A team follow-up uses the original
  task's working directory and its own home. The sandbox grants a review process only read
  and run access to that working directory. On a Codex account, it can also use that
  account's Codex home, `<data>/accounts/<name>/codex`, and no other account's. An
  Antigravity process can also read and write its account's Gemini directory,
  `<data>/accounts/<name>/gemini`, and no other account's. An OpenCode process can also read and
  write its account's data directory and its thread's directory under
  `<data>/accounts/<name>/opencode`;
- connect over TCP to ports 443 (https: Claude's API, `chatgpt.com` and `auth.openai.com` for
  Codex, the model providers of OpenCode accounts, and `WebFetch`), 53 (DNS over TCP), the
  hub's own port, for `/mcp`, and the port of an `HTTPS_PROXY` or `HTTP_PROXY` it is given.
  Only Antigravity and OpenCode processes can bind TCP sockets. Antigravity needs two ephemeral
  ports for its loopback listeners. Landlock grants bind on port zero and cannot restrict the
  bind to loopback. Code run by Antigravity can also request an ephemeral port on other
  interfaces. OpenCode needs one port for its own server: Fronde picks a free one at each start,
  and the sandbox lets the process listen on it and connect to it, on any address. Another
  process on the machine can take that port between the pick and OpenCode's start. OpenCode, given
  the port, then stops without connecting to that process (seen with 1.19.6): the turn fails, and
  the next start picks another port;
- open IPv4, IPv6 and netlink route sockets (read-only for your user: glibc reads the network
  interfaces through them when it resolves a name), and connected pairs of Unix stream sockets,
  which reach nothing but each other and carry the standard streams of the processes Node
  starts.

Everything else on disk is out of its reach. It cannot read or write `fronde.db` (with its `-wal`
and `-shm`), the memory files, unassigned directories under the data directory, the configuration directory
(`fronde.toml`, `master.key`, a systemd `.cred` file), any `{ file = "…" }` secret, systemd's
credentials (`$CREDENTIALS_DIRECTORY`, `/run/credentials`, `/run/user/<uid>/credentials`), or
your own files (`~/.ssh`, `~/.claude` and the rest of your home) outside what the grants above
name. Every path is resolved before it is granted, so a symbolic link cannot smuggle one in; a
bind mount or a hard link can, since neither is told apart from the place it shows: do not give
the agent's directories either. Before it starts the agent, Fronde refuses any grant that equals
or contains one of these: `[agent] read` naming the data directory is an error, a configuration
under `/etc` is an error, and a `PATH` entry that holds the data directory is left out with a
warning.

Your home (`$HOME`, and the home of your account in the password database) is guarded the same
way for the `PATH` and the adapter's install: a `PATH` entry that equals or holds your home is left
out with a warning, and an adapter installed in a directory that holds it is an error. A directory
inside your home can still be granted: an entry of the `PATH` such as `~/.local/bin`, the adapter's
`node_modules` in a checkout, or `[agent] read`. Fronde then logs a warning at every start that
names it, since the agent can read everything in it: keep secrets out of those directories.

The password database must hold the account of the user that runs Fronde. Without it, `$HOME` alone
could name another folder than your home, so Fronde grants nothing: with the sandbox on, it does
not start, a command source with its own sandbox does not start, and no command runs in an approved
folder. Some containers run a user that is not in `/etc/passwd`; the
[container image](../reference/container-image.md) adds its own. A lookup that fails, with a
directory service that is unreachable for instance, has the same effect. The root directory counts
as no home.

The helper also closes every file descriptor above the standard three before it starts the
agent: Landlock does not restrict a descriptor that is already open.

The agent cannot ptrace Fronde or read its `/proc/<pid>/environ` and `mem`, and, from ABI 6, it
cannot send Fronde a signal. It cannot gain privileges either: the helper sets `no_new_privs`, so
a set-user-ID program runs without its privileges, and the agent does not start if the kernel
refused it. Landlock only adds limits: the agent still runs as your user, under the usual file
permissions.

Fronde sets every variable of its environment the agent does not get to an empty value before it
starts the helper, so a `{ env = "…" }` secret's value never reaches it, and the helper makes
itself non-dumpable before it reads its environment, so that other processes of your user cannot
read it either. The agent's standard streams are pipes; when Fronde runs in a terminal, the agent
still has it as its controlling terminal, but cannot open it (`/dev/tty` is not granted) and holds
no descriptor to it, and the seccomp filter refuses `TIOCSTI` and `TIOCLINUX`, the `ioctl`s that
would type into it.

### No Unix sockets

Landlock checks a Unix socket reached by path only from ABI 9 (Linux 7.1). Before that, a
confined agent could still talk to whatever listens on a socket it can name, and some of those
would act for it outside the sandbox. The seccomp filter allows TCP and UDP sockets over IPv4
and IPv6, and netlink route sockets. For IPv4 and IPv6 it accepts protocol zero, TCP or UDP on
stream and datagram sockets. Protocol zero selects TCP for a stream and UDP for a datagram.
Other protocols, including Multipath TCP, fail with `EACCES` (permission denied). Landlock's TCP
port rules do not cover Multipath TCP.

The filter allows `socketpair()` for connected pairs of Unix stream or sequenced packet
sockets. It refuses Unix datagram pairs because they can send to other Unix datagram sockets
by path. It also refuses io_uring, which can create sockets directly. The agent inherits its
standard streams as pipes. Fronde opens other descriptors with close-on-exec.

The Unix socket restrictions block access to the following services:

- the systemd user manager: `systemd-run --user` would run any command unconfined, able to read
  `fronde.db` or the configuration;
- `systemd-creds --user decrypt`, which would decrypt a credential encrypted for your user, the
  master key among them;
- your session's D-Bus and, through it, the Secret Service keychain, which hands any unlocked
  item, the master key among them, to any process of your session;
- ssh-agent, gnupg's agent, and the Docker socket if your user may use it (which is root).

It costs Claude Code's cross-session messaging, which talks over a Unix socket in its temporary
directory and which Fronde does not use: Claude Code carries on without it. The filter covers
x86_64 and aarch64; a 32-bit x86 program, whose socket calls go through `socketcall`, is killed
at its first system call instead.

### What the kernel enforces

What the kernel can enforce depends on its Landlock version (its ABI). Fronde needs ABI 3
(Linux 6.2) for files: before it, Landlock cannot stop `truncate`, and the agent could empty
`fronde.db` or `fronde.toml` without opening them. It also needs seccomp filters, which every
kernel since Linux 3.17 has. The rest is applied when the kernel has it, and missing otherwise:

- TCP ports need ABI 4 (Linux 6.7): without it, the agent may connect to any TCP port;
- device `ioctl`s need ABI 5 (Linux 6.10): without it, the agent may send any `ioctl` to the
  devices it may open;
- signals and abstract Unix sockets need ABI 6 (Linux 6.12): without it, the agent may send
  Fronde a signal, and kill it (seccomp still refuses abstract sockets).

`fronde check` and the log at start say which apply and which are missing, for example
`agent sandbox: Landlock ABI 6 (files, TCP ports 443 53 8484, device ioctls, signals and abstract
sockets); seccomp: only TCP, UDP, netlink route sockets and connected Unix stream or sequenced
packet pairs, no io_uring`.

The sandbox runs on Linux. On macOS and Windows, the agent runs unconfined. Its shell can read
any file your user can read, including the master key file and `fronde.db`. It also has your
user's network access.

On Linux, with `[agent] sandbox = true`, the default, the agent does not start without Landlock,
with ABI 1 or 2, or where the seccomp filter cannot be installed: the chat answers *L'agent a
rencontré une erreur*, and the log says why and how to fix it. Debian 12's kernel (6.1) has ABI 2,
so there the agent needs a newer kernel, such as the one from `bookworm-backports`, or
`[agent] sandbox = false`.
`[agent] sandbox = false` runs the agent unconfined, with the explicit environment only, and
Fronde logs a warning at every start. There is no silent fallback. Only a configuration with one
account may choose it: with a second account, Fronde refuses to load the configuration.

What the sandbox does not cover:

- **UDP.** Landlock does not restrict it before ABI 10: the agent may send DNS queries, or any
  other UDP, to any host.
- **Hosts.** TCP is limited by port, not by host: `WebFetch` needs the open web on 443, so the
  agent can reach any https server.
- **Memory, CPU and processes.** These are not the sandbox's: with a systemd user manager,
  the agent runs in a scope capped by [`[agent.limits]`](../reference/configuration.md#agentlimits)
  (2 GiB, 2 CPUs and 512 tasks by default; see
  [Run as a service](../how-to/run-as-a-service.md#the-agents-scope)). `systemd-run` makes the
  scope and then becomes the helper, so the agent keeps Fronde's pipes and process group. A
  scope cannot sandbox (systemd refuses its sandboxing settings for one), so it adds nothing to
  what the agent may reach. Without systemd, as in a container, there is no scope: the
  container's limits apply, and the agent's OOM score and priority still favour Fronde. If the
  user manager makes no scope, the agent starts without one and Fronde logs a warning: a missing
  cap costs the machine some memory, never the agent's confinement. Whatever the case, the
  agent writes no core dump (`RLIMIT_CORE` 0), which would hold its tokens.

### A command in an approved folder

An agent cannot widen its own sandbox: Landlock only adds limits. To work elsewhere, it asks
Fronde to start a program in a folder (`exec_in_folder`, or `fronde exec`; see
[Let the agent work in another folder](../how-to/let-the-agent-work-in-another-folder.md)).
Fronde starts it, not the agent, through the same `fronde __confine` helper, as a new process
with new Landlock rules.

This needs Landlock ABI 6 (Linux 6.12) or later. It is a rule of this path: a command that you
approved must not signal Fronde or reach abstract Unix sockets. On an older kernel, Fronde still
starts the agent, which can then signal it (see
[What the kernel enforces](#what-the-kernel-enforces)), but it runs no command and says so.

The program may:

- read and run the system's directories, the `PATH` entries, the adapters' installs and the
  `fronde` program, as the agent may;
- read and write `/dev/null` and `/dev/full`, and read `/dev/zero`, `/dev/random` and
  `/dev/urandom`;
- read the approved folder, and write it only when the command asks to write and your approval
  says so;
- read and write the working folder of the conversation, so that the agent gets the results
  (only read it when the agent may only read it);
- read and write a temporary directory made for this command in the `tmp` of the agent's home,
  its `HOME` and `TMPDIR`, which Fronde removes when the command ends. Fronde creates and
  removes it through directory descriptors, so that a symbolic link the agent puts in place of
  `tmp` cannot move it;
- use the network as the agent does, with the same seccomp filter and the same TCP ports, but
  for Fronde's own: it cannot connect to the hub.

Landlock limits TCP connections by port only, not by address. The program reaches any service
that listens on a port the agent also reaches (443, 53 and the proxy's port), on loopback and on
your local network too.

The program's `HOME` and `TMPDIR` are inside the agent's home, which the agent can write. While
the command runs, the agent can read and write that folder: it can read the program's temporary
files, and put a configuration there that the program reads (a `.gitconfig`, for instance).

It does not get the agent's home, `[agent] read`, the files sent to the conversation, a
provider account's directory, or any token. Its environment is the agent's allow list with
`[agent] env`, `HOME` and `TMPDIR`. It has the agent's priority, OOM score and core dump limit,
and its own systemd scope with the limits of `[agent.limits]`, in the agents' slice.

It cannot read the environment or the memory of another process, the agent's among them,
although `/proc` is readable: Landlock grants that access only to processes of the same sandbox
or of one nested in it, and each command has a sandbox of its own. It can read what `/proc`
shows to every user, such as command lines.

Fronde runs no command whose folder, program or arguments hold a secret that it keeps, with or
without an approval: the card could not show the whole command, and every user of the machine can
read a command line. A program that needs the secret reads it from a file.

Fronde asks you before it starts the program, on a card that shows the whole command. It keeps an
approval for one command, for one conversation (in memory) or for good (the `exec_approvals`
table of `fronde.db`). An approval names a folder, with or without write access, and covers every
program that runs there. Fronde judges the folder after it resolves every symbolic link, and
refuses the folders that the
[how-to guide](../how-to/let-the-agent-work-in-another-folder.md#folders-that-fronde-refuses)
lists. Its rules for your home apply to `$HOME` and to the home of your account in the password
database. When the database does not give your account, or when neither home is a folder below
`/`, it refuses every folder. The helper opens the approved folder, the working folder and the
temporary directory without following any symbolic link: a path that changed after the check stops
the command.

These rules do not find every link to a credential. Fronde follows the links of the hidden
entries of your home and of the XDG base directories, not deeper ones: with
`~/.config/gh/hosts.yml` linked to `~/work/secrets/gh.yml`, you can still approve
`~/work/secrets`. It does not find hard links either: Landlock checks the path that a program
uses to open a file, so a hard link to a credential inside an approved folder is readable. Approve
a folder only if you know what it holds.

Only a turn that your message started may ask, and no sub-agent may. The command ends with that
turn, on **Stop**, on its timeout, or when the call is cancelled: Fronde kills its process group
and stops its scope. Without a scope, a process that left the group lives on, under the same
Landlock rules.

A program that you approve can read the whole folder and send it over port 443, as the agent can
with its own files. Approve a folder only if the agent may read everything in it. A program that
writes a folder can leave code there that you run later, a Git hook or a build script for
instance.

## Command source confinement

Fronde clears the command's environment on every platform. It passes the absolute entries
from `PATH`, `LANG`, and the secret variables in the source's `env` table. It also passes
`HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY` and `ALL_PROXY` in either case, and `SSL_CERT_FILE`,
`SSL_CERT_DIR`, `REQUESTS_CA_BUNDLE` and `NODE_EXTRA_CA_CERTS` when set. On Windows, it passes
`SystemRoot`, `TEMP`, `TMP`, `USERPROFILE`,
`APPDATA`, `LOCALAPPDATA` and `PATHEXT`. Fronde sets `HOME` and `TMPDIR` to the source's
home. The `env` table can override `HOME`. The source's home remains the command's working
directory. On Unix, Fronde creates it with mode 0700. A secret stored for `stdio:<name>` can
only be opened by that command source.

Command sources run without a sandbox by default. On Linux, set `sandbox = true` in the
source entry to enable it. Landlock grants read access to system and installation
paths. It grants write access to the source's own home and the standard sandbox devices.
Landlock ABI 4 or later restricts TCP connections to `connect_ports`. The seccomp filter is
the same one used for agents. The Linux helper sets declared variables at the final process
launch so those names cannot affect the helper.

If you opt in on a platform or kernel without Landlock and seccomp, Fronde logs a warning
and starts the command with the user's filesystem and network access. On Linux when the
systemd user manager is available, Fronde uses the per-process limits from `[agent.limits]`
in a scope under `fronde-sources.slice` for every command source.

## Requests

A card is answered only from a signed-in page, and the answer is checked
against the card on the server: options the card did not offer, a second pick on a question with
one answer, or an answer to a closed request are refused, and the request does not change. The
refusal goes to that page only and is never logged; a message that does not parse is logged with
its position only, never its content. A question card is not for secrets: `user_ask` tells agents
never to ask for a password or key, and its answers are kept in `fronde.db` as an audit trail.
Secrets have their own card, `user_secret` (see above).
Cards show agents' text as text, never as HTML. See [Requests and cards](requests.md).

## Forms from agents and servers

The agent's forms (`AskUserQuestion`) and, with the same rules, upstream MCP servers' are cards.
Their texts are the asker's, cleaned and capped as any card's, and checked by `Card::check`
(every text's cap, no hidden character, at most 64 KiB as JSON) before they are written. An
answer gives back only what the card asked: an offered option's value, a text, a number within
its bounds, a toggle. Nothing is chosen for you: a toggle starts off whatever the asker suggests,
a suggested address is filled in only when it is a web address, and a form that is one plain
choice is sent only once you pick.

An upstream server is trusted to ask, not to decide, and only on behalf of a call:

- Its card is headed with its
  name and marked *(serveur MCP)*, so that it never reads as Fronde's own; `fronde` and
  `assistant` cannot be a source's name.
- A form is shown only while a call to that server is in flight, and one card at a time per
  server: any other form is cancelled unseen, and the warnings about refused forms are logged at
  most once a minute per server, so a server cannot fill the chat or the log.
- The card says whose call the server was serving (*Pendant un appel de Fronde*, or of an outside
  client), and closes when the last call to the server ends, when the server cancels its request,
  after at most 10 minutes, and, when the assistant alone was calling, with the assistant's turn
  (*Stop* or its end).
- An upstream server's card, like the agent's own form, expires when Fronde restarts: the call
  that waited on it is gone, and its answer must never reach anyone else. Only a thread's own
  `user_ask` and `user_secret` cards get a late answer as a message, in that thread only (see
  [Late answers](requests.md#late-answers)); an answer to a server's card, to the agent's own
  form or permission, or to an outside client's card never does.
- Forms are advertised to servers only when the chat runs; otherwise a form sent anyway is
  cancelled unseen.

**A form is not for secrets.** The answer reaches the asker as typed, and stays in `fronde.db` as
an audit trail. Fronde declines a form unseen, telling the asker only that it does not show it,
when the text around anything typed reads like it asks for a secret: the message, and the name,
title and description of every text and number field and of every question that takes free text.
The rule looks for words such as *password*, *passcode*, *secret*, *token*, *CVV*, *IBAN*, *OTP*,
*2FA*, *mot de passe*, *clé*, *jeton* or *identifiant*, and, in a field's own name or title only,
*code*, *PIN* and *key*, which a question's text uses harmlessly (*quel style de code ?*). Words
are read however written: after NFKC normalisation and case folding, with digits read as the
letters they mimic (`p4ssw0rd`), look-alike letters read by their Unicode confusable skeleton (a
Cyrillic `а` as `a`), and invisible characters ignored, so they cannot split a word. A field with `format: password` is declined too.

This catches an honest asker's mistake, not a hostile one. A server, or a page the agent read,
can word a question so that no rule sees it, and phish through the card's own text. The card
says where the answer goes (*Ce que tu saisis est envoyé à « github » (serveur MCP)*) on every
form that is not Fronde's own. **Never type a password or a code into a card's text box**; a
secret has its own card, `user_secret`, whose value never reaches the agent.

## Untrusted content

Text from the web, an email or a document can carry instructions written by someone else. Nothing
read from an external source is saved to memory automatically: the hub's instructions and
`memory_add`'s own description say to save only what you said or confirmed, and the system prompt
says web results are untrusted. To save a fact derived from an external source, use
`memory_propose` and review the change in the chat.

## Wasm components

Components get no filesystem, sockets, environment or arguments. Their HTTP goes through a gate
that denies every origin not allowed for that component, does not follow redirects and does not
let the component set `Authorization` or `Cookie`. An allowed name that resolves to a local
address (loopback, private network, shared 100.64.0.0/10, link-local, cloud metadata, or any of
those carried in IPv6) is refused too, unless that origin is allowed as local: a public name
cannot be pointed at the host, its network or its cloud's metadata service. Origins are compared
after the URL standard normalises them, the same way for the configuration and for each request:
`http://0x7f.1`, `http://127.0.0.1:80` and `http://127.0.0.1` are one origin, as are
`[0:0:0:0:0:0:0:1]` and `[::1]`. The connection goes to the host the gate matched, and the `Host`
header names it, not the request's spelling of it. A request with a port that is not a number
from 0 to 65535 has no origin and is denied. The host adds the credentials for an allowed origin
itself, so a component never holds a secret it could leak elsewhere. Each call has a memory cap,
a CPU budget and a timeout. What a component writes to its standard error goes to Fronde's log,
as warnings under its name, at most 100 lines a call.

A credential travels only over https, or over plain http to this machine (`localhost` exactly, a
loopback address such as `127.0.0.1` or `::1`, or a loopback written as IPv4-mapped IPv6,
`::ffff:127.0.0.1`). `localhost.`, with the final dot, is not this machine: the system's resolver
may send that name to DNS, which can answer with any address. The unspecified address (`0.0.0.0`,
`::`) is not loopback either. After resolving the name, Fronde checks again: a credential over
plain http goes only when every address the name resolves to is a loopback one, and the request
is refused otherwise. A CalDAV server on the local network served over plain http must move to
https, or Fronde must run on the same machine, for the component to send it a password. In
Docker, the same machine means the container: a CalDAV server on the Docker host reached over
plain http (`host.docker.internal`) does not get credentials, so use https there.

A component asks and the configuration grants. Its manifest lists the origins and credentials it
wants; its `[[sources]]` entry may grant only those, and never more (an origin or a credential the
manifest does not ask for is refused). The grant is bound to the SHA-256 of the `.wasm` file and
of the manifest. The `fronde` binary carries the hashes of the components built with it from this
repository: an entry without hashes is approved only when its files are exactly those. Any other
component needs both hashes written in its entry, which also pin a shipped one: after an update,
the component is skipped until you read the new manifest and copy the new hashes from
`fronde check`. An entry without hashes may also be approved by an approval stored in
`fronde.db`, which names the source and both hashes: it approves only those files for that
entry, and never overrides hashes written in an entry. Only the owner will store one, from the
chat (planned); no tool writes them. A path never approves anything, and nothing in Fronde loads
a component without going through that check: the loader takes only what the check returns, and
the file is hashed again as it is compiled. No tool can grant or approve anything.

This makes `fronde.db` an approval authority, and a weaker one than the configuration. File
modes keep other users out, but any process running as Fronde's user can write the database: the
agent and the tools it runs included. Such a process can store an approval for files of its
choice under an entry without hashes. Hashes pinned in the entry close that door, since they
always win over stored approvals: pin every component in a `fronde.toml` that Fronde's user
cannot write (owned by another user, or mounted read-only), and approval stays out of the agent's
reach. The agent's sandbox keeps it from opening `fronde.db` itself, and from having the systemd
user manager write it; any other process of your user can still write it, so pin the hashes
anyway.

A component's tools start with the prefixes its manifest declares, which no other source may
use: a component cannot shadow the hub's tools or another source's. See
[Configuration](../reference/configuration.md#kind--component).

## Python sandbox

Agents run Python for calculations in CPython 3.15 built for WASI preview 1, inside the same
wasmtime engine as components but with a linker of its own that holds WASI preview 1 and nothing
else. A module that imports anything more, sockets or HTTP among them, cannot be instantiated.
Each run gets a fresh instance, so nothing carries over from one run to the next: no globals, no
imported modules, no files.

What a run is granted:

- its arguments, which are fixed: the interpreter in isolated mode and Fronde's own runner;
- standard input, which carries the code, the data and the user's time zone as JSON;
- standard output, to a buffer in memory of at most 64 KiB, which carries the reply;
- standard error, discarded for match previews and otherwise sent to Fronde's log as warnings
  under `python`, at most 100 lines a run. The socket functions of WASI preview 1, which would
  each log a warning, are replaced by ones that fail silently: no socket exists here;
- the clocks and random numbers;
- one directory, the standard library, read-only at `/lib`.

It gets no environment variables, no other directory, no network and no way to start a process
or a thread. There is no `/tmp`: nothing a calculation needs is worth a writable directory, which
would be one more thing to clean up and to bound. Prints are captured in memory by the runner.

Each run has its limits, which end that run with an error that says what to change and leave the
hub and the next run untouched:

| Limit | Value | Why |
| --- | --- | --- |
| Memory | 256 MiB | CPython reserves 40 MiB at start; loading and grouping 100 000 rows of JSON needs about 56 MiB in all. Only the pages touched are used. |
| CPU | about 10 s of running time | Counted as for components; time spent waiting is free. Python under WASI is about four times slower than native. |
| Wall clock | 30 s, waiting for a turn included | A run cannot hold a tool call open longer, even while sleeping: every wait (`time.sleep`, `select`, `poll`) is a timer on Fronde's async runtime, never a blocked thread, so the timeout cancels it. Only lookups and reads of the standard library run on the calling thread, which keeps imports fast; the stock WASI would also sleep there when a lone relative timeout is asked for, so that setting covers the preopened directory alone. A test runs `select` and `poll` with a 60 s timeout on a runtime with a single thread and checks that both stop at the timeout while another run finishes. |
| Runs at once | 2 | Each may use 256 MiB and a core; a third waits for a turn within its 30 s. |
| Code and data | 16 MiB | The JSON sent in is refused above it, before anything runs. |
| Open files and streams | 128 at once | Imports open one file at a time; a run over the cap is stopped. |
| Output | 64 KiB | Results and prints go back to the agent's context: aggregates, not rows. Prints keep their first 16 KiB. |

Fronde runs only the CPython build it pins: the SHA-256 of `python.wasm` is written in Fronde's
source, and the file is hashed and compiled from the same bytes, at start. Any other file is
refused with its hash. The standard library is not hashed. It only ever runs inside the sandbox,
so changing it gains nothing the code sent to the tool could not already do, and changing it
needs write access to the installation, which would also allow replacing the `fronde` binary.

For [match previews](../reference/tools.md#preview-matches) the host reads only the local
operation catalogue, service policy and selected journal statuses. It derives the node, thread
and turn from Fronde, not the script. The script receives UTC, not the user's time zone, and
receives no service descriptions, journal bodies or tool dispatcher. Only a direct chat message
can start a turn that may preview matches. The host uses the message's origin in the running
node, not a display name or tool argument. It checks the same thread and turn before starting
and again before returning either matches or an error.
A service lease limits a number of writes, not their contents. A preview never requests or uses
a lease, even if an earlier run has one.

## The central

The central is fully trusted. Each paired node treats relayed requests as requests from its
signed-in owner. The central can act as that owner on every linked node. The central holds
every person's password hash and sees all relayed traffic in memory.

The node token authenticates the node to the central. Only TLS authenticates the central to
the node. Plain HTTP and WebSocket connections are for loopback use.

An attacker who controls the central's host can:

- Read and change relayed requests and responses, including chats and answers to requests.
- Act as the owner of any connected node. For example, the attacker can read its threads or
  start a turn through its web interface.
- Read or change the people, nodes and pairing codes recorded in `central.db`.

Without `[server] node_domain`, all the nodes of a person share the origin of the central. The
pages of one node can use the person's sign-in on the central, and act there on their other nodes.
So one compromised node, or one hostile page that a node shows, reaches every node of the person.

With `node_domain`, each node has its own origin. Its pages cannot read or use the sign-in of the
central or the pages of another node. The central's cookies are `__Host-` cookies, which a
subdomain cannot set for another host. The central checks the `Origin` of each change. The hosts
stay one site for the browser, so a node can still set cookies for the whole domain, fill the
cookie store of the domain, or make the browser load an address of another node without reading
the answer. See [ADR 0023](decisions/0023-fronde-central.md).

A copy of `central.db` alone lets an attacker forge a sign-in cookie for any person in the copy
whose password hash is still current. The central signs the cookie with the password hash
(ADR 0023). Like the node's cookie in ADR 0003, the cookie is stateless. The session of a node
origin is not: `central.db` holds the digest of its cookie, which gives no access by itself.

## Paired machines

A node can accept the links of other nodes of its owner ([ADR 0025](decisions/0025-node-pairing.md)).
It keeps only the SHA-256 digests of the pairing codes and of the node tokens. A paired node
treats relayed requests as requests from its signed-in owner, as it does for a central. So the
node that accepts can act as the owner on each paired node. The paired node cannot send requests
to the node that accepts over the link.

The browser shows each machine on an origin of its own, `<id>.localhost`, with a cookie of that
host only. The pages of a machine cannot read or use the sign-in of the node that accepts, and no
request for their origin reaches its pages or endpoints. The relay removes `Set-Cookie` and
`Clear-Site-Data`, and does not relay the script of a service worker.

The central does the same with `[server] node_domain` (see [The central](#the-central)).

A route uses https, so that no network reads the node token or the relayed traffic. Plain http
is accepted only on loopback. A route that refuses the token does not get it again until the
node restarts.

## What is out of scope

- Several people on one Fronde: one Fronde serves one person. Run one per person.
- Encryption at rest, beyond stored secrets: file modes keep other users out, but not someone
  with the disk, who finds the memory, the conversation and, with the file backend and unless it
  is kept on another disk, the master key that opens the stored secrets. Protect the data
  directory with the machine's own means.
- TLS: Fronde has no built-in TLS. Put the node and the central behind a reverse proxy for https.
