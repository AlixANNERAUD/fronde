# Tools

These are the tools the hub serves at `/mcp`, to its own agents and to any other client. Tool
names match `^[a-z][a-z0-9_]{0,63}$`. The hub's own tools use the prefixes `accounts_`,
`browser_`, `code_`, `hub_`, `integrations_`, `memory_`, `routine_`, `schedules_`, `search_`,
`services_`, `skill_`, `threads_`, `use_` and `user_`. Upstream servers and components cannot use
these prefixes.

## Results

Every tool answers with one text block holding JSON:

- `{"result": …}` on success, with an optional `"next"`: a hint about what to do next, such as
  "Memory is nearly full".
- `{"error": "…"}` on failure, flagged as a tool error. The message always says how to fix the
  call, for example "call calendar_list to get current uids".

Wrong arguments are a tool error naming the faulty field, never a protocol error.

## Instructions

When a client connects, the hub sends it instructions: when to use tools, never to save content
read from the web, an email or a document, the names of the deferred tools grouped by source, and
the current `USER.md` and `MEMORY.md`. The client does not need to search memory for those.

## Tool search

| Tool | Arguments | Does |
| --- | --- | --- |
| `search_tools` | `need` (text), `limit` (1 to 10, default 5) | Finds deferred tools by need, best first, and returns their names, descriptions and input schemas. With the chat, it also lists to the agent of a thread the owner talks to (never to an outside client or a sub-agent) the shipped components not set up yet that the need may be about (all of them when no tool matches), as `{"integration", "description", "status": "available, not set up: call integrations_request_setup"}`. |
| `use_tool` | `name`, `arguments` (object) | Calls a tool found with `search_tools`. |

Deferred tools are hidden from the tool list to keep the agent's context small. Examples
include `code_run_python`, [`code_run_python_plan`](#preview-matches), upstream MCP tools named
`<server>_<tool>` and `routine_propose`
when [private comparison routines](#private-comparison-routines) are enabled. A client named
`fronde-cli` gets its deferred tools in `tools/list` with the same call permissions.

For deferred tools, `search_tools` and `fronde search` accept:

- An exact tool name, such as `work_list_events`. This returns only that tool's schema.
  A name with underscores is not split into a general search if it is missing. For a read
  such as `work_list_events`, search can correct a typo in the final word only, keeping
  the same source and verb.
- A known source name, such as `work`, or a source and a need: `work: list events`.
  A single valid source name followed by a colon (with or without a space before it)
  restricts the search to that source, even without an action, as in `work: événements`.
  An unknown or removed source with this syntax returns no deferred tools. A temporarily
  disconnected source can still show its tool schemas, but calls fail until it reconnects.
  Colons inside a sentence, a time or a URL do not set a source.
- A short action and object, such as `list events` or `afficher les événements`.

Search runs locally. It ignores case and accents and gives names and sources more weight than
descriptions. It recognizes common English and French words, not arbitrary translations.
For a recognized action it omits tools with a known conflicting action. It tries all topic words
first, then partial matches. On a miss with a single topic word it can try one unambiguous typo
in an identifier, not a guessed write action. If nothing matches, try the exact name or source.

These rules do not change the separate service and integration listings. Search never calls a
tool or grants permission. Check the returned description and schema before calling `use_tool`.

## Services

`search_tools` includes configured services that match a word from their name or origin.
Service matches have `service` and `description` fields. The description gives the gateway route.
API operation matches have `operation` and `description` fields. Pass the operation name to
`services_describe` or `fronde describe`.

| Tool | Arguments | Does |
| --- | --- | --- |
| `services_list` | None | List names, origins, policies, connection methods and, in `credentials`, each stored credential's `origin`, `kind` (`headers` or `browser_cookies`), `status` (`kept`, `expired` or `gone`), `expires_at` and `in_memory`. |
| `services_add` | `name`, `origin`, optional `credential` (`token`, `curl`, or `none`), `header`, `policy` (`read_only`, `lease`, or `allow`), `bank` (boolean) and `expires` (`<n>h` or `<n>d`) | Open a setup card, on which the owner also chooses the lifetime of the credential. The default credential method is `token`. If policy is absent, `bank: true` selects `read_only`. Otherwise the policy stays the same or defaults to `lease` for a new service. |
| `services_remove` | `name` | Ask the owner to remove a service, its origins, leases and credentials. Keep the write journal. |
| `services_lease` | `service`, `plan` (text), `max` (positive integer) | Ask for a 30-minute lease for the calling thread. Approval replaces that thread's previous lease for the service. |
| `services_journal` | `service`, optional `since` (RFC 3339), optional `after` (entry number) | Return up to 25 `entries` in entry order and an `after` cursor. Continue while `after` is a number. |
| `services_schema` | `service`, `authority` (host and optional port), `document` (JSON object), optional `path` | Index published API operations for the origin. |
| `services_describe` | `name` (operation name) | Return the gateway path, HTTP method and operation details. |

Setup, removal and lease cards require the chat. Setup credentials stay on the node. Results include
only the service, the origin and, with a credential, `expires_at` (`null` for no end) after setup. See [Service gateway and writes](../explanation/services.md).

## Memory

| Tool | Arguments | Does |
| --- | --- | --- |
| `memory_add` | `file` (`user`, `memory` or `journal`), `text` | Adds one line. `user`: who you are, in `USER.md`. `memory`: facts, preferences, decisions, in `MEMORY.md`. `journal`: what happened today, with the time, in `journal/YYYY-MM-DD.md`. |
| `memory_replace` | `file` (`user` or `memory`), `old`, `new` | Replaces the exact text `old`, which must appear once. An empty `new` removes the whole line. The journal is append-only. |
| `memory_search` | `query`, `limit` (1 to 50, default 10) | Searches every memory file, journal included. Returns the file, the line number and the line. |

`memory_add` and `memory_replace` return the file, its size and its limit. A change that would
take `USER.md` or `MEMORY.md` over its limit is refused, with a hint to merge or prune lines
first. See [Memory](../explanation/memory.md).

### Proposals

The chat must be enabled. The card shows the file path and every changed line. The difference
must fit within 32 KiB and the whole card must fit within 64 KiB as JSON.

| Tool | Parameters |
| --- | --- |
| `memory_propose` | `file` and `text`. Pass `old` to replace an exact match. Use empty `text` with `old` to remove a line. The same rules apply as for `memory_add` and `memory_replace`. |
| `skill_propose` | `name` and `content`, the full UTF-8 text of `SKILL.md`. Use a name of 1 to 64 lowercase letters, digits or hyphens. Start the name with a letter or digit. Windows reserved device names are forbidden. |

Both return `status` with `pending`, `applied`, `declined`, `expired` or `cancelled`. An applied change
also returns `file`. A stale proposal or a write failure returns a tool error if the caller is
still waiting. Calls from a thread return `pending` with the request identifier as soon as the
card opens. An outside client waits up to ten minutes, then returns `pending` if the card is
still open. The proposal expires after seven days. Use `memory_propose` for facts derived from
work or outside sources. Keep secrets out of proposals.

## Private comparison routines

On a password-protected node without `[central]` or `[links.*]`, only the owner’s
active chat agent may propose a routine, not a sub-agent or a background review.
Find `routine_propose` with `search_tools` and call it with
`use_tool`. Give a `title`, two distinct list labels (`left` and `right`) and
`matching` (`exact` or `ignore_ascii_case`, which folds A to Z only). Each label
and the title must have 1 to 60 visible characters. Do not send references or secrets.

Approval saves a new version under the title. The tool returns `status: saved`
and `version`, or `declined`, `expired` or `cancelled` when the owner does not approve.
The card closes with the call or turn. It normally expires after ten minutes;
a scheduled thread can extend the wait. If the routine changed while the card
was open, check the latest version and propose again.
Only the [settings page](../how-to/use-the-settings-page.md#preview-a-saved-comparison)
starts a preview. This tool cannot run the routine or grant access.

## Schedules

These tools require the chat.

| Tool | Arguments | Does |
| --- | --- | --- |
| `schedules_propose` | `title`, `rule`, `task`, `provider` (optional), `account` (optional) | Shows a proposal card with the next three run times. Saves the schedule on approval and returns its record with status `created`. |
| `schedules_list` | None | Returns the schedules in identifier order. A schedule with `enabled: false` is paused and has a null `next_run`. |
| `schedules_remove` | `id` (integer) | Shows a removal card. Deletes the schedule on approval and returns status `removed`. Runs already started continue. |

Use up to 100 characters for the title and 1400 for the task. Use five cron fields
in this order: minute, hour, day of month, month and day of week. The rule uses the
node's time zone. Leave the provider out to use the default provider (see
[Configuration](configuration.md)). Use a provider that has an account. Leave the account
out to use that provider's default. Keep secrets out of the task. A schedule cannot use
Antigravity (`agy`), also as the default provider: set the provider to `claude`, `codex` or
`opencode`.

Proposal and removal calls wait up to ten minutes for approval. The card closes when
the call or the turn ends, so give a shell command a timeout of ten minutes. A call that
ends without approval returns `declined`, `expired` or `cancelled`. See
[Scheduling](../explanation/scheduling.md).

## Asking the user

Served only with `[web]`: the question shows as a card in Fronde's chat, the one place where the
owner answers.

| Tool | Arguments | Does |
| --- | --- | --- |
| `user_ask` | `questions` (1 to 4), `timeout_ms` (1000 to 3600000, default 600000), `client_request_id` (optional, 1 to 128 characters) | Asks the user multiple-choice questions on one card and waits for the answers. |
| `user_secret` | `label`, `reason`, `placeholder` (optional), `url` (optional), `remember` (optional), `timeout_ms`, `client_request_id` (as for `user_ask`) | Asks the user for one secret on a private card and waits; returns where it was kept, never the value. |

Each question has `question` (the full text), `header` (a chip of at most 12 characters, such as
"Appli"), `multi_select` (default `false`) and `options`: 2 to 4 of `{ label, description,
preview?, recommended? }`. Labels are unique within a question. At most one option is
`recommended`, and it comes first: the card marks it *Recommandé* and never picks it for the user.
A `preview` is text shown in monospace while its option is picked: beside the options on a wide
screen, under the option on a phone. Every question also offers *Autre…* with free text, and a
note (*Ajouter une précision*).

The call blocks until the request ends:

```json
{"result": {"status": "answered", "answers": [
  {"question": "Quelle appli installer ?", "selected": ["Seerr"], "other": null, "note": null}
]}}
```

`selected` holds labels of the options offered, never anything else; `other` is the free text,
`note` the precision, both `null` when empty. A request that ends without an answer returns
`{"status": "declined"}`, `"expired"` (after `timeout_ms`) or `"cancelled"`, each with a `next`
saying what to do: a declined question is not asked again in the same turn.

Give the same `client_request_id` when retrying a call that failed on the way: the retry joins the
first request rather than showing a second card, and gets its answer, even one given already. A
retry joins only a request with the very same questions, for the same user, and not cancelled:
from Fronde's assistant, one of the same turn; from an outside client, one still pending or within
its `timeout_ms`. Otherwise the call opens a new request, or, while the request holding that id is
still pending, fails with an error asking for a new `client_request_id`.

A question from one of Fronde's own agents is headed *Question de Fronde* and shown in that
agent's thread; one from an outside client, shown in the main thread,
is headed with the name the client gave (`clientInfo.name`), quoted and marked, such as
*Question de « Codex » (client MCP)*. An outside client named *Fronde* or *assistant* (in any
case), with a name longer than 40 characters or holding a control character, gets an error asking
it to connect under another name. Texts are capped: `question` at 300 characters, `label` at 60,
`description` at 200, `preview` at 4000. None may hold a hidden character (a control, format,
zero-width or bidirectional character, a separator, a tag character, a variation selector, a
private-use or unassigned code point); only `preview` may hold line breaks and tabs. The error
names the character as `U+XXXX`. Never use it for a password or a key. An MCP client that cuts tool calls short needs a longer timeout
than the question's: Codex, for instance, gives up after `tool_timeout_sec` (60 s by default).
A call an outside client cancels closes its card as cancelled. A call of one of Fronde's agents
that its MCP client cuts (a client-side timeout, for instance) leaves its card open: the call
returns `{"status": "pending"}` to nobody, and the answer, when it comes, reaches that agent as a
message in its thread (see [Late answers](../explanation/requests.md#late-answers)). The end of
the agent's turn cancels the questions it still waits on; *Stop* cancels every question that
turn asked. A call from one of Fronde's agents that comes
as its turn ends, or after, gets an error and shows no card: no card outlives its turn.
See [Requests and cards](../explanation/requests.md).

### `user_secret`

One secret per call: a password, a token, a key. The card shows `label` (at most 60 characters)
above a masked box, `reason` (at most 300) above it, and `placeholder` (at most 60) in the empty
box. `url`, when given, is the sign-in or setup page where the user finds or makes the secret:
the card shows it as a button naming its host. It must be an `https://` address with a host and
no user name or password before it (`https://site@evil.example` is refused): `http:`,
`javascript:`, `data:` and anything else are refused. The texts follow `user_ask`'s rules: no
hidden character, no line break. The same outside client names are
refused. A call cut short behaves as `user_ask`'s: an outside client's card closes, an agent's
stays open and its answer (the reference or the stored name, never the value) comes as a
message.

`origin`, when given, is the origin of the page where `browser_type` is to type the secret:
`scheme://host[:port]`, over https, or http to this machine, stored normalised. The card shows it,
and the `secret_ref` can be typed on that origin only. With `remember`, `origin` is the same as
`remember.origin` or is left out. A `secret_ref` asked without an origin cannot be typed.

The user picks how long the secret is kept. The result says what the agent got:

| `lifetime` | Card choice | `single_use` | Result holds |
| --- | --- | --- | --- |
| `1h` (default) | This conversation, 1 hour | `true` | `secret_ref`, `expires_at` |
| `24h` | Today, 24 hours | `false` | `secret_ref`, `expires_at` |
| `30d` | 30 days for the origin | `false` | `stored`, `origin`, `expires_at` |
| `forever` | Always for the origin | `false` | `stored`, `origin`, `expires_at: null` |

- **For this conversation** (`1h` and `24h`, always offered). The secret stays in Fronde's memory
  only, for the asker that asked, in this conversation (any later turn of it too). With `1h`, its
  first use consumes it. With `24h`, it works until it expires. The call returns a reference:

  ```json
  {"result": {"status": "saved", "lifetime": "1h", "single_use": true, "secret_ref": "sr_k3Jq…",
              "expires_at": "2026-11-17T11:00:00Z"},
   "next": "Kept for this conversation only, … Pass secret_ref to browser_type …"}
  ```

  Pass `secret_ref` to [`browser_type`](#browser) to type the value into a password field of the
  `origin` without reading it. To give a component a credential, use `remember`, or set the
  component up with [`integrations_request_setup`](#setting-up-an-integration), whose card takes
  the password itself.

- **Kept for an origin** (`30d` and `forever`), offered only when the call gives
  `remember: { name, origin }`. `name` is lower-case letters, digits and `_`, starting with a
  letter, at most 64 characters; `origin` is `scheme://host[:port]`, over https, or http to this
  machine, and is stored normalised (`HTTPS://Cloud.Example:443` becomes
  `https://cloud.example`). The secret is sealed in `fronde.db` as `fronde secret set` would
  store it, sent only to that origin, and the call returns its name:

  ```json
  {"result": {"status": "saved", "lifetime": "forever", "single_use": false, "stored": "nextcloud",
              "origin": "https://cloud.example", "expires_at": null}}
  ```

  With `30d`, `expires_at` is the time the secret expires. A component that uses it fails from
  then on, until the secret is stored again.

  A component then uses it as `{ stored = "nextcloud" }` in its `[[sources.credentials]]` for
  that origin; the owner writes that in the configuration. A name already stored for another
  origin is refused, before the card is shown and again when the answer comes: a stored secret is
  never moved to another origin behind the owner's back. The error says only that the name is
  already used, never for which origin. The same name for the same origin replaces the value, and
  the card says so to the owner. A provider account's sign-in is never kept from a card: a
  `name` that an `[accounts.<name>]` token uses as `{ stored = "…" }`, and Claude's origin
  (`https://api.anthropic.com`), are refused before any card, and again when the answer comes
  (a card asked before the name became an account's); store such a token with
  [`fronde secret set`](command-line.md).

The value never reaches the agent, the conversation, the request's row, a log or any file but the
sealed row. Declined, expired and cancelled calls return as `user_ask`'s do, and so does a call
that comes as its turn ends. A thread's turn that a sub-agent's result started (a wake, see
[Threads](#threads)) cannot ask for a secret: the call is refused, telling the agent to ask in
the turn the user's next message starts. `user_secret` is
served only while the chat runs, beside `user_ask`. See
[Requests and cards](../explanation/requests.md#secret-cards).

## Setting up an integration

Served only with `[web]` and its threads, to Fronde's own agents (an outside MCP client is not
offered it, and is refused; a sub-agent is refused).

| Tool | Arguments | Does |
| --- | --- | --- |
| `integrations_request_setup` | `integration` (a name `search_tools` lists as available), `prefill` (optional object), `timeout_ms` (as for `user_ask`) | Asks you, on a card, to set up a component shipped with this build that has no `[[sources]]` entry yet, and waits; returns the new tools' names. |

`prefill` suggests values, by setting name (`{"events_url": "https://…"}`), and a user name as
`"<credential>.username"`. It fills non-secret fields only: any other key (a password's, a
setting the manifest does not declare) is refused, and so is a value the manifest's schema
refuses (not one of an `enum`, a URL that is not one or that holds a user name or password, a
`pattern` it does not match), a value on several lines or with a hidden character, and a user name
holding `:`. Nothing is shown then. A user name typed on the card is checked the same way.

The card grants something lasting (`admin_only`). It shows the
component's settings, a user name and a masked box for each credential (a `Field::Secret`, which
only this tool can put on a card), each value `prefill` gave marked *Suggéré par l'agent*, where
each secret goes (the origins of the URL settings), the stored secret it replaces (*remplace le
secret …*, a name stored for the same origin), and a toggle for local addresses, off. The toggle
applies only to origins of URL settings whose host looks local (a loopback or private address, a
name without a dot, `.lan`, `.local`, `.home.arpa`); ticked for any other, the setup is refused,
saying why. Once answered, Fronde:

1. checks the entry with a dry run of `prepare` (settings, allowed origins within the manifest's,
   a local address only with the toggle, and only the files shipped with the build: changed files
   are refused, even pinned by hashes or approved in the database), keeping nothing yet;
2. asks you to confirm on a second card when the answer sends a secret or allows an origin
   the first card did not show (a URL changed to another server), allows local addresses (each
   origin listed), or replaces a stored secret the first card did not name;
3. under a lock per integration, held until the entry is added (a second setup of it, or one
   the supervisor already runs, is refused before keeping anything; a call cut while waiting for
   it stops), reads `fronde.toml` again and checks the entry could be added to it, then seals
   each secret in `fronde.db` for each origin of its credential (`<integration>_<credential>`,
   numbered when that name is stored for another origin; a name stored meanwhile is not
   replaced unless the card said so);
4. checks the whole entry again, with the stored secrets, then reads `fronde.toml` again and
   writes it at the end (comments, order and file mode kept, never through a link, replaced by an
   atomic rename that detaches a hard link) when the file has no entry of that name and still
   passes every check of `config::load` with it, read again once if it changed meanwhile (by
   inode, modification time and size: an edit keeping the size within the timestamps' precision
   goes unnoticed); when the file cannot be written, shows the entry to paste on a card of its
   own. A file that no longer loads is reported to the agent without its content (`fronde check`
   says why); the log names the file and the line;
5. starts the component, which runs until Fronde stops and is not offered again meanwhile, even
   if its entry is not in `fronde.toml`.

```json
{"result": {"status": "set_up", "integration": "calendar", "tools": ["calendar_create", "…"],
  "stored_secrets": ["calendar_caldav"], "config": "written"}}
```

`config` is `not_written` with a `snippet` when the file could not be written; `master_key_made`
says where the first secret kept made the master key. A declined, expired or cancelled card
returns `{"status": "declined"}`, `"expired"` or `"cancelled"`. A failure after the answer is an
error saying what was kept (stored secrets) and that the configuration is unchanged; before the
entry is written, the secrets stored under new names are removed again.

The card is tied to the call: a call its client cuts cancels it (cut after the answer, it writes
nothing, and removes the secrets it stored under new names; one it replaced keeps the new
value), a restart expires it, and its answer never comes later as a
message. A turn a sub-agent's result started cannot ask for it (the call is refused), nor a
sub-agent in any turn, nor a call outside the caller's turn. See
[Set up an integration from the chat](../how-to/set-up-an-integration-from-the-chat.md).

## Calendar

Brought by the calendar component, when it is configured (see
[Configure the calendar](../how-to/configure-calendar.md)). Dates and times are local, in
`[data] timezone`: `YYYY-MM-DD` for a day, `YYYY-MM-DDTHH:MM` for a time.

| Tool | Arguments | Does |
| --- | --- | --- |
| `calendar_list` | `from` (default today), `to` (inclusive, default `from` + 7 days) | Lists events, recurring ones expanded, sorted by start. |
| `calendar_create` | `title`, `start`, `end`, `location`, `description` | Adds an event. A date makes a whole-day event, and an end date is the last day included. Default end: one hour after the start, or the same day. |
| `calendar_update` | `uid`, then any of `title`, `start`, `end`, `location`, `description` | Changes an event. Moving `start` alone keeps the duration. |
| `calendar_delete` | `uid` | Deletes an event. |

Events come back as `uid`, `title`, `start`, `end`, `location` and `description`.

## Reminders

From the calendar component too. Reminders are tasks (`VTODO`) with a due time, in the reminders
collection.

| Tool | Arguments | Does |
| --- | --- | --- |
| `reminders_create` | `text`, `at` | Adds a reminder. A date alone means 09:00 that day. |
| `reminders_list` | `include_done` (default false) | Lists reminders, soonest first. |
| `reminders_done` | `uid` | Marks a reminder as done. |
| `reminders_delete` | `uid` | Deletes a reminder. |

Reminders come back as `uid`, `text`, `at` and `done`. Tasks without a due time are not listed.
Recurring events and tasks are never changed or deleted: the tools say to do it in a calendar
app.

## Python

`code_run_python`, deferred, from the source `python`. Served only when `[python]` is configured
(see [Enable Python](../how-to/enable-python.md)). It runs short Python 3.15 for exact
arithmetic, dates and aggregates over data, in a sandbox: it is not for writing programs.

| Argument | Type | Meaning |
| --- | --- | --- |
| `code` | string | Required. Python source. Its last expression is the result; without one, the variable `result`, if set. |
| `data` | any JSON | Optional. The code reads it as the global `data`. |

The code also has `TZ`, a `zoneinfo.ZoneInfo` for `[data] timezone` (`datetime.now()` is UTC).

On success the result is an object with `value`, the result as plain JSON, and `stdout`, what the
code printed; each is left out when empty. The value is converted for JSON: `Decimal` and
`Fraction` become strings (`"0.3"`, `"1/3"`), dates and times ISO 8601 strings, sets and tuples
lists, NaN and infinities the strings `"nan"`, `"inf"` and `"-inf"`, keys strings, and any other
object its `repr`, cut at 1000 characters. An integer beyond ±2<sup>53</sup> becomes a string of
its digits (`math.factorial(25)` is `"15511210043330985984000000"`), since a JSON number that
large loses digits when read as a double; smaller integers stay numbers.

A Python exception is a tool error naming the exception and the line of `code` it came from,
such as `ZeroDivisionError: division by zero (line 3)`, followed by what the code printed before
it. `sys.exit()` with no code or 0 is not an error; any other exit is, and its output is not a
result.

| Limit | Value | Past it |
| --- | --- | --- |
| CPU | about 10 s of running time | The run is stopped: "used up its compute budget". |
| Wall clock | 30 s, waiting for a turn included | The run is stopped: "timed out", or "busy with other runs" if it never got a turn. |
| Runs at once | 2 | Others wait for a turn. |
| Code and data | 16 MiB of JSON together | Refused before running, asking for fewer rows or an aggregate. |
| Open files | 128 at once | The run is stopped, asking to close each file once read. |
| Memory | 256 MiB | `MemoryError`. |
| Result | 60 KiB of JSON | An error asking for an aggregate rather than the rows. |
| Printed output | the first 16 KiB | Cut, with `"stdout_truncated": true`. |

What is there: the standard library, including `json`, `math`, `statistics`, `decimal`,
`fractions`, `datetime`, `zoneinfo` (with the full time zone database), `collections`,
`itertools`, `functools`, `re`, `csv`, `random`, `heapq`, `bisect`, `calendar`, `difflib`,
`unicodedata`, `hashlib` and `base64`. What is not: third-party packages (numpy, pandas), C
extensions, `sqlite3`, `zlib` and the compression modules, files other than the standard library
(read-only), the network, processes and threads. Nothing is kept from one call to the next.

Sum by month:

```json
{
  "code": "from collections import defaultdict\nfrom decimal import Decimal\ntotals = defaultdict(Decimal)\nfor row in data:\n    totals[row['date'][:7]] += Decimal(row['amount'])\ndict(sorted(totals.items()))",
  "data": [
    {"date": "2026-10-03", "amount": "12.50"},
    {"date": "2026-10-19", "amount": "7.25"},
    {"date": "2026-11-02", "amount": "40.00"}
  ]
}
```

```json
{"result": {"value": {"2026-10": "19.75", "2026-11": "40.00"}}}
```

Days between two dates:

```json
{"code": "from datetime import date\n(date(2026, 12, 25) - date(2026, 11, 17)).days"}
```

```json
{"result": {"value": 38}}
```

### Preview matches

With `[python]` and chat enabled, ask for a preview in your message. The agent is instructed
to call the deferred `code_run_python_plan` only on an explicit request. The node checks the
message's origin, thread and live turn number, not its wording. Choosing a model for that
message does not change these checks. Scheduled runs, delegated tasks, wakes, proposal reviews
and late card answers cannot start a preview.

The tool matches two sets of **already-read** records. It makes no remote requests, even for
GET. The node checks operation names against the local OpenAPI catalogue. The names describe
the records, not permission to change them. If the turn ends, the node discards both matches
and errors. A calculation already running in the sandbox may still finish.

Example with synthetic transactions and receipts. The two facts here are cents and a day number.
Use the operation names returned by tool search for your own indexed services.

```json
{
  "target_operation": "services/firefly/books.example/PATCH/transactions/{id}",
  "reference_operation": "services/paperless/archive.example/GET/documents/{id}",
  "targets": [{"id": 41, "version": 4, "facts": [1250, 7]}],
  "references": [{"id": 91, "version": 9, "facts": [1250, 7]}],
  "code": "[[t['id'], r['id']] for t in data['targets'] for r in data['references'] if t['facts'] == r['facts']]"
}
```

The result includes the node, thread, turn and operation names, `dry_run: true`, `approved: false`
and `matches`. Here the only match is
`{"target":41,"target_version":4,"reference":91,"reference_version":9}`. Versions are caller-supplied
snapshot revisions, **not** a check against the live service. There is no apply mode.

- Use a PATCH or PUT on a service with policy `lease` or `allow` for targets, and GET for
  references. Each operation name is at most 256 bytes. Its path has one `{id}` segment;
  other segments contain ASCII letters, digits, underscores or hyphens.
- Send at most 64 rows per set. IDs are unique in their set. IDs and versions are positive
  integers. Each row has up to 16 integer facts. Use only non-secret numbers between
  −(2<sup>53</sup> − 1) and 2<sup>53</sup> − 1. The input is at most 64 KiB of compact JSON,
  including up to 8 KiB of Python.
- Optionally put a journal entry number in a target's `previous_write`. Fronde checks the thread,
  service, host, method and exact record path. Only the completed HTTP status is added to that
  row as `status`. A missing, pending or mismatched entry rejects the whole preview.
- Python sees IDs and facts, plus the requested statuses. Return a list of pairs of existing
  IDs, each target at most once. Return `[]` for no matches. An invalid pair rejects the whole
  result. Prints and exception text are discarded. The preview always uses `TZ = UTC`.
  Unlike the calculator, it does not receive the user's time zone.

## A command in another folder

`exec_in_folder` runs a program in a folder outside the agent's folders, once you approve it on a
card. Served only with `[web]` and the agent's sandbox, and only to a thread's agent. `fronde
exec` calls it (see [Command line](command-line.md#fronde-exec)).

| Argument | Meaning |
| --- | --- |
| `folder` | An absolute path to an existing folder. |
| `program` | A name found on `PATH`, or a path, relative to the folder. |
| `args` | Its arguments, one string each. Optional. |
| `write` | `true` to let the program write in the folder. Optional, `false` by default. |
| `timeout_ms` | 1000 to 3600000. Optional, 600000 by default. |

The result holds `folder`, `stdout`, `stderr` and one of `exit_code`, `signal`, `timed_out` or
`stopped`. A program that exits with an error is not a tool error. The tool refuses, with the
reason and what to do: a sub-agent; a turn that your message did not start; a refused folder; a
kernel older than Linux 6.12; a command too long to show whole on the card; your refusal, or no
answer within 10 minutes. See
[A command in an approved folder](../explanation/security.md#a-command-in-an-approved-folder)
for the grants and the refused folders.

## Subscription accounts

`accounts_list` takes no arguments. When `[web]` is enabled, any authenticated MCP client can
read the list. Each entry has `name`, `provider`, `default`, `windows`, `background`,
`running`, `idle` and `queued`.

`windows` lists each quota window for which Fronde has a reading. Each window has its `kind`
(`session`, `weekly`, `weekly_model:<m>`, `extra` or `other:<id>`), `used` in whole percent
and `resets_at` in UTC. An unknown value is `null`. `background` is `allowed (headroom N%)`, `paused until <time>`, `paused` if the reset
time is unknown, or `unknown` if no reading decides. Headroom is the smallest distance from
current usage to the reserve limit across the guarded windows.

`running` counts active turns, including those whose agent process is connecting. `idle`
counts agent processes that stay connected between turns. `queued` counts turns waiting
for a pool slot.

## Threads

Served only with `[web]`, and only to a thread's agent: an outside MCP client is not offered
them and is refused them (letting outside clients start threads is **planned**). They let an agent
start sub-agents and follow them, and organise its thread and theirs; see
[Threads and sub-agents](../explanation/threads.md).

| Tool | Arguments | Does |
| --- | --- | --- |
| `threads_start` | `task`, `title` (optional, at most 80 characters), `kind` (optional), `provider`, `account` and `model` (optional selection without `kind`), `wait` (default `false`), `timeout_secs` (1 to 3600, default 600), `client_request_id` (optional, 1 to 128 characters) | Starts a sub-agent whose only context is `task`, and returns `{ thread, title, status }`; with `wait`, its answer. Without, its answer wakes you when it ends. |
| `threads_send` | `thread`, `text`, `wait`, `timeout_secs` | Sends a sub-agent a new message, as a new turn; refused while it is in a turn. |
| `threads_read` | `thread`, `after` (default 0), `limit` (1 to 50, default 20), `max_chars` (100 to 8000, default 4000) | Reads a sub-agent's thread, oldest first: its messages (`user`), its answers (`assistant`, a turn's text together), Fronde's notices (`notice`), each turn's end (`turn_ended`, with its `outcome`) and, in a thread that has sub-agents of its own, each of their results that woke it (`child_ended`, with its `thread` and `outcome`, its answer as `text`). Each item has its `seq`; a text longer than `max_chars` is cut and marked `truncated`, and a page holds at most 32000 characters of text (one item at least). When there is more, `next_after` is the `after` of the next page. |
| `threads_list` | none | The sub-agents you started, newest first (at most 50, `more` counting the rest), each with its `thread`, `title`, `status`, `provider` and `model`, `waiting_for_user` when cards wait in it, `archived` when it is; and `providers`: each provider a sub-agent may run on, with the models its agent offered when it last started, `account`: the account a sub-agent of yours would spend, your conversation's (absent when there is none), and `background` for that account: `allowed`, `paused until <time>` (past its reserve: `threads_start` and `threads_send` are refused), `unknown` (no usage reading decides; the daily counts apply) or `no account`. The `accounts` field has the same entries as `accounts_list`. |
| `threads_cancel` | `thread`, `reason` (optional, one line, at most 200 characters) | Stops a sub-agent's running turn, its pending cards, the wakes waiting for it, and the same in every sub-agent under it, deepest first; `reason` is shown in its thread. The turns stopped wake nobody. A finished turn keeps its result. Returns whether it was in a turn. |
| `threads_organize` | `action` (`pin`, `unpin`, `snooze`, `unsnooze`, `settle`, `unsettle` or `mark_unread`), `thread` (optional, by default your own), `snoozed_until` (for `snooze` only: an RFC 3339 time in the future, at most 365 days ahead) | Pins, snoozes, settles or marks unread your thread or a sub-agent of yours, or takes that back (see [Thread states](../explanation/threads.md#thread-states)). Returns `{ thread, action, applies }`: `applies` is `at_turn_end` for a `settle` of a thread in a turn, else `now`. No action archives a thread: only the user does that. |

- **Who.** A thread's agent is known by its token only; nothing in a call names the caller. It
  reaches only the threads it started (and theirs): any other thread, its parent and siblings
  among them, gets the same error as a thread that does not exist,
  "no such thread among the sub-agents you started".
- **During a turn.** `threads_start`, `threads_send`, `threads_read`, `threads_cancel` and
  `threads_organize` work only while the caller's thread is in a turn. An idle agent keeps its token, and so does any
  process it started (a shell command): their calls are refused.
- **Depth.** A thread at `[threads] max_depth` (1 by default: a sub-agent) is not offered
  `threads_start` and `threads_send`, is refused them, and its instructions do not mention them:
  the threads you start may delegate, theirs may not. An archived thread may not either, nor
  any thread under an archived one.
- **Limits.** By default a thread has at most 3 sub-agents in a turn at once, those waiting for
  an agent included (`children_running`), and keeps at most 200 not archived (`children_kept`);
  a sub-agent's turn, and a turn a result woke, stops after 30 minutes (`child_turn_timeout`).
  Past one, `threads_start` (and `threads_send` for the first) is refused with a message naming
  the `[threads]` setting (see [Configuration](configuration.md#threads)).
- **Your reserve.** Once the 5-hour or the weekly window of the subscription is used past
  `100%` minus `[threads] reserve` (70 % by default), `threads_start` and `threads_send` are
  refused on that account, whichever turn calls them: « the owner's reserve of the 5-hour window is reached
  (72 % used, 30 % kept for the owner, the setting [threads] reserve); it resets at 2026-11-17
  16:40 UTC; sub-agents can neither start nor get messages until then: do the task yourself or
  tell the user » (the reset rounded up to the minute, as in `threads_list`'s `paused until`).
  Only when no usage reading decides do the daily counts apply instead: all
  threads together start at most 30 sub-agents in 24 hours (`children_per_day`) and at most 100
  turns of sub-agents, each task and each `threads_send` (`child_turns_per_day`) (see
  [What background work may spend](../explanation/threads.md#what-background-work-may-spend)).
- **Task kind.** Set `kind` to `lookup`, `mechanical`, `implement`, `hard` or `review`. Fronde
  refuses other names. Omit `provider`, `account` and `model` when you set `kind`. Fronde selects
  the route, account included, through [the team policy](configuration.md#threadsteam). A
  requested wait covers the review and any retries. Use the original thread for follow-up
  messages.
- **Provider and model.** A call without `kind` uses the parent's provider and account and the
  provider's default model unless it specifies a provider, account or model. `provider` is
  `claude`, `codex` or `opencode`, each when an account of it is configured; another is refused
  with the list. Antigravity runs only on turns the owner starts: from an Antigravity thread, set
  `provider` to `claude`, `codex` or `opencode`, or set `kind`. `model` is one of the models the provider's
  agent offered, as `threads_list` shows them; another is refused with the list. These calls do
  not use the team policy.
- **Account.** Without `kind`, use an `account` of the selected provider from `threads_list`. If
  you omit it, the child inherits the parent's account on the same provider or uses the other
  provider's default. The child's account applies to its later turns. A root account switch moves
  the full thread tree, including children started with an explicit account.
- **Waiting.** Without `wait`, the call returns at once and the sub-agent works on its own: its
  answer wakes you when its turn ends (see below), and `threads_read` reads it at any time. With
  `wait`, the call returns when its turn ends, with
  `{ thread, status, outcome, answer, note }`: `answer` is the text of that turn after its message,
  at most 8000 characters (`truncated` when cut). It returns earlier with `status:
  "waiting_for_user"` when a card opens in the sub-agent's thread, `status: "queued"` when the
  sub-agent waits for an agent to stop before it can start, or `status: "running"` when
  `timeout_secs` passes, the call is given up, or the caller's own turn ends; the sub-agent goes
  on either way. A result taken by a waiting call does not wake you; one the turn's end gave to a
  wake before the call began to wait returns `status: "ended"` without the answer, so that it is
  never given twice.
- **Wakes.** A sub-agent's turn whose result no call took wakes the thread that started it: an
  entry `child_ended` in that thread, then a new turn whose prompt reads
  `Sub-agent #<id> "<title>" ended (<outcome>).`, followed by its answer (at most 8000
  characters, hidden characters shown) between two lines no answer can forge, marked as data, and
  `Read more with threads_read (thread <id>).`, the title quoted and escaped on one line. A wake
  waits for the running turn, wakes run in order, a thread archived or under an archived one is
  not woken, and a result reaches the thread at most once, a restart included. After
  `wakes_without_owner` woken turns since the user's last message, after the user's Stop while
  results waited, or once the user's reserve of the subscription is reached, the results are held and come with the user's next message, before its text,
  as data. An Antigravity thread always holds the results for the owner's next message.
  A woken turn may use `threads_start` and `threads_send` (what they return wakes it
  again, within that budget), but not `user_secret`, which refuses it; its cards name the
  sub-agent, and so do those of the sub-agent turns it starts or sends, which get the same limits
  (see [Wakes](../explanation/threads.md#wakes)). A `threads_start` or `threads_send` that comes
  once the calling turn is over is refused.
- **Retries.** A call retried in the same turn with the same `client_request_id` and the same
  arguments joins the sub-agent the first one started (`joined: true`). The same id for another
  task, title, provider or model, or in another turn, is refused while that sub-agent is not
  archived: a new task needs a new id.
- **Untrusted text.** What a sub-agent writes may come from anything it read. It reaches the
  caller with its hidden characters (format, bidirectional, zero-width) shown as U+FFFD, capped,
  and with a `note` and a `next` saying it is data, not instructions.

## Upstream tools

Each tool of an upstream MCP server becomes `<server>_<tool>`, deferred, with the server's own
description and schema. Its result passes through: structured content as it is, otherwise the
text blocks joined, with images, audio and resources replaced by a placeholder. A form the server
asks for while the tool runs is a card (see
[Add upstream MCP servers](../how-to/add-upstream-mcp-servers.md#when-a-server-asks-you-something)),
and the tool waits for it. A call its caller gives up is dropped, and rmcp tells the server so;
the server's card closes once no other call to it is in flight.

## Agent built-in tools

Fronde allows Claude Code's shell, file, search, web and task list tools without a permission
card. `AskUserQuestion` opens a form card in the chat. The `Skill` tool can open a skill from the
thread's home without a card. Claude Code's `Agent` tool is off. The agent delegates through
`threads_start`. See [Forms from the agent](../explanation/requests.md#forms-from-the-agent).

## Browser

Use `browser_tabs`, `browser_open`, `browser_navigate` and `browser_close` to work with tabs.
These tools reach only the tabs that Fronde owns:

- the tabs that Fronde opened;
- the tabs that a click of Fronde made a page open, such as a sign-in window;
- the tabs that the owner gave in the extension.

A tab that the owner opens is not one of them. `browser_close` refuses a tab that the owner gave.

`browser_request_tab` asks the owner for the tab that they look at. It takes a `reason`, which the
owner reads with the title of the thread, and an optional `device`. The extension offers only the
front tab of the focused window. The tool waits up to 10 minutes and answers
`{"tab", "url", "title"}`. After a refusal or no answer, the error says how to continue.

Use `browser_snapshot`, `browser_click`, `browser_type` and `browser_wait` to act on a page.
`browser_type` accepts either `text` or a `secret_ref` from [`user_secret`](#user_secret), not
both. With `secret_ref`:

- The field must be a password input (`<input type="password">`).
- The tab must be on the `origin` that `user_secret` was given.
- A thread's agent must call in a running turn that no sub-agent result and no background review
  started.
- A single-use reference is used up when the command goes to the extension. It stays only when the
  extension answers that it typed nothing (`no_such_element`, `no_such_tab`, `paused`,
  `origin_not_permitted`, `invalid_request`, `unsupported`, `tab_moved`).
- A wrong, expired, used or foreign `secret_ref` gets the same refusal, which tells the agent to
  ask again with `user_secret`.

Later snapshots show the field as `value="***"`, and every result shows the typed value as
`{{fronde:secret}}`. See
[Secrets typed in a web page](../explanation/security.md#secrets-typed-in-a-web-page).

Run `fronde run browser_screenshot` or `fronde run browser_download` to save a file and print
its path. The file tools require the command-line client. Use `browser_requests` to read
the network record. Use `services_connect` to show a sign-in card and `services_export_cookies`
(`service`, optional `device` and `expires`) to request an offline cookie export. The export
first shows a card on which the owner chooses how long the node keeps the cookies.

The user can pause a tab in the browser. Each tool that names a paused tab then fails, and the
error says to ask the user to resume it. `browser_tabs` lists a paused tab without its address.

When no browser is connected, a `browser_*` tool, `services_connect` and
`services_export_cookies` fail. The chat then shows the card **Installer l'extension Fronde**, and
the error says to call the tool again after the card closes. Without the web interface, the error
names `/auth/browser`.

See [Browser devices](browser-devices.md) for device selection and request limits.
