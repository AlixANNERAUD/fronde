# Pages and endpoints

## Always served

| Method and path | Answer |
| --- | --- |
| `GET /ws/browser` | Extension WebSocket. Accepts JSON messages up to 16 MiB. Requires a pairing code or device token. Accepts an absent Origin or a `chrome-extension://` or `moz-extension://` origin. |
| `GET /health` | `200 ok`. No authentication. |
| `/mcp` | The hub's MCP server, over Streamable HTTP. Requires `Authorization: Bearer <token>`, else `401`: `server.token`, or the token Fronde gives one of its agent processes, which names that agent's thread and is refused once the process is gone. |

`/mcp` does not check the `Host` header: every request must carry the token, which a page on
another site cannot know.

## Service gateway

Use `/s/<token>/<service>/<host>/<path>` or send `Authorization: Bearer <token>` to
`/s/<service>/<host>/<path>`. The token follows the same rules as `/mcp`. Use the host and
optional port exactly as `fronde services ls` shows it. The stored origin supplies the scheme.
The gateway forwards the method, path, query and body. It adds credentials for that origin
and removes connection-specific headers. It returns the upstream redirect status.
It rewrites relative and same-origin `Location` values to gateway paths and removes
`Location` values that point to another origin. It removes `Set-Cookie` and passes
response bodies with their original encoding.

`GET` and `HEAD` bypass the write policy. A write refused by the policy returns
`403`. Writes under `lease` require a thread token and an approved lease with capacity.
A missing service returns `404`. An unlisted host returns `403`. A browser service returns
`503` when the extension is offline and the node has no matching exported cookies.
A credential or cookie export that expired, or that a restart lost, returns `502` with the
command that asks the owner for it again.
If the origin returns `401` or `403`, follow the `Fronde-Service-Hint` header to renew access.

For URL examples and journal details, see [Service gateway and writes](../explanation/services.md).

## With `[web]`

| Method and path | Answer |
| --- | --- |
| `GET /` | The chat of the main thread. Without a sign-in, a redirect to `/sign-in`. |
| `GET /t/<id>` | The chat of thread `<id>`. Without a sign-in, a redirect to `/sign-in`. |
| `GET /threads` | The thread list, full screen (on a wide screen it also sits beside the chat). Without a sign-in, a redirect to `/sign-in`. |
| `GET /new` | An empty chat whose first message starts a thread. Without a sign-in, a redirect to `/sign-in`. |
| `GET /connections` | The **My connections** section (services, machines and accounts). Without a sign-in, a redirect to `/sign-in`. |
| `GET /settings` | The [settings page](../how-to/use-the-settings-page.md) opens **My profile**, or **Administration** with `?section=administration`. Without a sign-in, a redirect to `/sign-in`. |
| `GET /auth/settings` | The settings page's data, as JSON: the accounts (name, provider, default, signed in, how they sign in, usage windows, the sign-in under way), the schedules, private routine versions (only on a password-protected personal node without an outgoing link) and whether the password can change. Requires the same sign-in as the chat. No token or password. Only a direct [personal profile](../how-to/use-the-settings-page.md#delegated-work) with a readable `on_rejection` gets `review_policy`: the startup rule’s `state` and, only for `threshold`, `rejections_per_step` (1 to 255). |
| `POST /auth/settings/delegated-work` | JSON `{"on_rejection":"stop"}` stops author retries after a rejected review. `{"on_rejection":"node"}` restores the node policy. Returns `204`, `400` for invalid input or `403` outside the direct, signed-in [personal profile](../how-to/use-the-settings-page.md#delegated-work). `GET /auth/settings` includes `on_rejection` only for that profile: `"stop"`, `"node"` or `null` if unreadable. |
| `POST /auth/settings/accounts` | JSON `provider` and `name`: adds the account to `fronde.toml`. |
| `DELETE /auth/settings/accounts/<name>` | Removes the account from `fronde.toml` and deletes its sign-in. |
| `POST` and `DELETE /auth/settings/accounts/<name>/sign-in` | Starts or stops the sign-in of a Codex or Antigravity account. `GET /auth/settings` shows its page and code. |
| `POST /auth/settings/accounts/<name>/model` | JSON `model`: the `provider/model` that the threads of an OpenCode account run on when they name none. An empty `model` removes it. `400` for a model of a provider that the account does not connect. |
| `POST /auth/settings/accounts/<name>/providers/<id>/key` | JSON `token`: the API key of the model provider `<id>` of an OpenCode account, stored sealed in `fronde.db`. |
| `POST /auth/settings/accounts/<name>/providers/<id>/sign-in` | Starts OpenCode's own sign-in of the model provider `<id>` of an OpenCode account. `GET /auth/settings` shows its page and code. |
| `POST /auth/settings/accounts/<name>/code` | JSON `code`: the Antigravity authorization code. |
| `POST /auth/settings/accounts/<name>/token` | JSON `token`: the Claude token, stored sealed in `fronde.db`. |
| `POST /auth/settings/schedules/<id>` | JSON `{"enabled": false}` pauses a schedule. `{"enabled": true}` resumes it at the next time in its rule, without catch-up. Repeating the current state does nothing. Returns `204`, `404` if missing or `400` for an invalid request or a rule that cannot resume. `GET /auth/settings` shows `enabled` and a null `next_run` while paused. |
| `DELETE /auth/settings/schedules/<id>` | Deletes the schedule, or `404`. |
| `POST /auth/settings/routines/preview` | Send a saved `revision` from the signed-in owner's `routines` list plus two fresh arrays of references, `left` and `right`. Returns one-based line numbers: `matched` pairs, `left_only`, `right_only`, `ambiguous_left` and `ambiguous_right`. No write or external call. `400` for invalid input, `403` when unavailable, `404` for a revision not on this owner's node, `413` above 256 KiB. |
| `POST /auth/settings/password` | JSON `current`, `new`, `again`: writes the new password, signs every other browser out, ends the sessions of the paired machines and sets a new cookie. `429` while another check runs. |
| `GET /auth/machines` | JSON with `peers` (`id`, `name`, `platform`, `connected`, `can_start`, `route`, `last_seen`), `links` (`name`, `routes`, `active`, `problem`) and `can_open`. Only a connected machine with `can_start: true` offers a new conversation. Requires the same sign-in as the chat. |
| `POST /auth/machines/code` | Makes a pairing code: JSON `{ "code" }`. Requires web sign-in and the same origin. |
| `POST /auth/machines/<id>/open` | JSON `{ "url" }`: the address that opens the machine on `<id>.localhost`, with a token that works once, for 60 seconds. `403` unless the page is on this node at a loopback address, with a web password configured, a valid sign-in cookie and the same origin. A relayed page cannot open another machine. |
| `POST /auth/machines/<id>/new` | Same checks and response as `open`, for a new conversation. Takes no destination URL, draft or attachments. `404` if no longer paired, `503` if offline, `409` when the current connection does not offer it. |
| `POST /auth/machines/<id>/remove` | Removes the machine: its token stops working, its connection and the relayed sockets close. Requires web sign-in and the same origin. |
| `POST /node/pair` | Another node pairs: JSON `{ "code", "node_id", "name", "platform" }`. Answers `{ "token" }`, or `403` with the reason as text. A wrong code waits one second. One attempt is checked at a time, that second included; another one meanwhile gets `429`. |
| `GET /node/ws` | A paired node's WebSocket, with `Authorization: Bearer <token>` and `Fronde-Node-Protocol: 1`. The optional `Fronde-Peer-New: 1` offers a new conversation for this connection only. A wrong protocol version gets `400` with both versions in the text, and an unknown token gets `401`. |
| `GET /auth/services` | The configured services in name order. Each JSON entry has `name` and `origins`. Requires the same sign-in as the chat. |
| `GET /sign-in` | The sign-in page. |
| `GET /auth/browser` | List paired browser devices. Requires web sign-in. |
| `GET /auth/browser/setup` | How to install the browser extension. Requires web sign-in. |
| `GET /auth/browser/fronde.xpi` | The signed Firefox package, as `application/x-xpinstall`. Without a sign-in, `403`. Without a package, `404`. |
| `POST /auth/browser/pair` | Issue a pairing code. Requires web sign-in and the same origin. |
| `POST /auth/browser/<id>/revoke` | Revoke the device. Requires web sign-in and the same origin. |
| `POST /auth/sign-in` | Form field `password`. The password of `[web] password`: sets the sign-in cookie and redirects to `/`. Anything else: a redirect to `/sign-in?error=1`, after one second. One attempt is checked at a time, that second included: another one meanwhile is redirected to `/sign-in?error=2` at once, unchecked. Only from Fronde's own pages: an `Origin` header naming another host than `Host` (or not https while `secure_cookie = true`), or none, gets `403`. |
| `POST /auth/sign-out` | Clears the cookie, closes the chat's sockets and redirects to `/sign-in`. `403`, the cookie kept, unless `Origin` names the same host as `Host` (over https while `secure_cookie = true`). |
| `GET /ws` | The chat's WebSocket, described below. |
| `POST /ws/attachments?name=<name>` | Uploads one [file](../how-to/send-files.md). The body is the file's bytes. `name` is the file's name, which Fronde cleans and never uses as a path. Answers `201` with JSON `id`, `name`, `media_type` and `size`. Requires the same sign-in as the chat (`401`) and an `Origin` that names the same host as `Host` (`403`). A body over `[web] attachment_size` gets `413`. A pause of 60 seconds in the upload gets `408`. An upload gets `429` with a French message in plain text if 10 uploads are in progress or if it would leave more than 50 unsent files or more than 10 times `[web] attachment_size` in unsent bytes. The upload expires after 24 hours unless a message sends it. |
| `GET /ws/attachments/<id>` | One uploaded file. Requires the same sign-in as the chat (`401`). PNG, JPEG, GIF and WebP answer with their type and `Content-Disposition: inline`. Every other file answers `application/octet-stream` and `Content-Disposition: attachment`. Unknown identifier: `404`. |
| `DELETE /ws/attachments/<id>` | Deletes an unsent upload and answers `204`. Requires the same sign-in as the chat (`401`) and an `Origin` that names the same host as `Host` (`403`). An unknown identifier gets `404`. A file that a message already sent gets `409`. |
| `GET /ws/projects/<thread>` | The [Git task](../how-to/work-on-a-git-project.md) of this thread as JSON `{ "project", "branch", "base", "base_commit", "github" }`. `github` is the owner-provided `owner/repo`, or `null`. No local path or remote URL. Requires chat sign-in (`401`, also for local `auth = "none"`); `403` for another origin and `404` for a thread without a binding. |
| `GET /ws/files/<thread>?path=<path>` | The entries of a folder of the working folder of thread `<thread>`, folders first, as JSON `{ "root", "entries", "truncated" }`. Each entry has `name`, `kind` (`folder`, `file`, `link` or `other`), `size` and `modified`. `path` is relative to the working folder; empty for the folder itself. At most 5000 entries. Requires the same sign-in as the chat. `400` for a path with `..`, `.`, an empty part or a leading `/`; `403` for an `Origin` of another host; `404` for an unknown thread or folder. |
| `GET /ws/files/<thread>/raw?path=<path>` | The bytes of one file. PNG, JPEG, GIF, WebP and UTF-8 text show inline (`text/plain` for HTML and SVG); anything else is an attachment. The type comes from the bytes. With `download=1`, any file is an attachment. Without it, a file of more than 10 MiB gets `413`. A symbolic link that leads outside, a file with more than one name and a special file get `403`. Same sign-in and `400` and `404` as the listing. |
| `GET /ws/files/<thread>/changes?log_id=<id>` | [Change history](../how-to/browse-thread-files.md#review-changes-by-turn), as JSON `{ "project", "turns" }`. Each summary has `seq`, `files` (count), `additions`, `deletions` and `partial`. Newest first, at most 20. A thread without a project has `project: false` and an empty list. Direct access requires the owner's sign-in cookie (`401`, including local `auth = "none"`); a relay requires its own owner session. Both routes require the exact `log_id` from the thread's WebSocket hello. Foreign origin: `403`. Unknown thread or missing or different log: `404`. |
| `GET /ws/files/<thread>/changes/<seq>?log_id=<id>` | The saved observation for the turn started by event `seq`, as JSON `{ "seq", "files", "partial" }`. Each file has `path` relative to the checkout, `change` (`added`, `deleted` or `modified`), `patch` (unified hunks), `additions` and `deletions`. Same access as the list. Missing or expired turn: `404`. |
| `GET /assets/…` | The interface's files, cached for a year: their names change with their content. |
| Other paths | Files of the built interface, else `404`. |

Every `/auth/settings` change requires the sign-in and an `Origin` that names the same host as
`Host`, as `/auth/sign-out` does: else `303` to `/sign-in`, or `403`. A refusal is `400` (`404`
for an unknown schedule) with a JSON `error`, a French sentence that says what to fix.

The chat pages, document pages, `/connections`, `/settings` and `/sign-in` serve the same web
interface.
If the build is missing, the server returns `503`. The response names `FRONDE_SITE_ROOT`, its
current value and `mise run interface-build`. The server serves compressed static files when
the browser accepts their encoding.

### The origin of a paired machine

A request whose `Host` is `<id>.localhost`, with the identifier of a paired machine, never reaches
this node's own pages or endpoints, also with `[web] auth = "none"`.

| Request | Answer |
| --- | --- |
| `GET /auth/machines/enter?token=<token>` | Exchanges the token for the cookie `fronde_peer_session`, sets `fronde_peer_name` and `fronde_peer_origin`, and redirects to `/` for `open` or `/new?from=machines` for `new`. The new page also needs `Fronde-Peer-New: 1` on its response. If the connection or interface loses support, `409` instead of opening the home conversation. In simple mode the page offers to open the existing conversation. A used, expired or foreign token gets `403`. |
| Any other request with the cookie of this machine | Relayed to the machine, WebSockets included, without this node's cookies. `Set-Cookie`, `Clear-Site-Data` and `Service-Worker-Allowed` are removed from the answer, and a request for the script of a service worker gets `404`. An `Origin` of another page gets `403`. A machine that is not connected gets `503`. |
| Any request without that cookie | `403`, on a page of this node. A WebSocket closes with code 4401. |

The three cookies hold for the host `<id>.localhost` only, for 30 days. `fronde_peer_session` is
`HttpOnly`. A sign-out, a new password on the settings page or a restart of this node ends every
session.

For a custom `FRONDE_SITE_ROOT`, the node offers a new conversation only if `index.html`
starts with the two lines below and does not repeat the marker. Keep it only if the interface
handles `/new?from=machines` without silently opening an existing thread. Other builds still
support **Open**.

```html
<!doctype html>
<html lang="fr" data-fronde-peer-new="1">
```

### The sign-in cookie

The cookie is `fronde_session`: `HttpOnly`, `SameSite=Lax`, `Path=/`, and `Secure` when
`secure_cookie = true`. Its value is the HMAC-SHA256 of the password under a key derived from
`server.token`. Fronde stores nothing: a restart signs no one out, and a new password or a new
`server.token` signs every browser out. A password changed on the settings page does it at once,
and gives that browser a new cookie. It lasts 30 days, and each signed-in page and socket
starts the 30 days again. Signing out clears it from the browser; a copy of the value taken
before stays valid until the password or `server.token` changes. The name `fronde_session` is
historical: Fronde keeps no session. Sign-in attempts have no total limit. Their rate is about
one wrong password a second, all clients together.

With `[web] auth = "none"` there is no cookie and no sign-in: `/auth/sign-in` and
`/auth/sign-out` redirect to `/`, and a request to a page, a file of the interface, a form or `/ws`
whose `Host` is not `localhost` or a loopback address gets `403`.

### Security headers

The pages, assets and forms carry:

| Header | Value |
| --- | --- |
| `Content-Security-Policy` | `frame-ancestors 'none'` |
| `X-Content-Type-Options` | `nosniff` |
| `Referrer-Policy` | `same-origin` |

`GET /ws/attachments/<id>` and `GET /ws/files/<thread>/raw` have
`Content-Security-Policy: default-src 'none'; frame-ancestors 'none'` instead.

### The chat WebSocket

`GET /ws` upgrades only when the `Origin` header names the same host as `Host`, over https while
`secure_cookie = true`, else `403`.
Without a sign-in, it upgrades and closes at once with code `4401`, which the page reads as
"sign in again": a refused upgrade would look like a network failure. A sign-out
(`POST /auth/sign-out`) closes every socket with code `1012`; each page reconnects, and only a
browser that still has the cookie gets back in.

Messages are JSON objects tagged by `type`. A page's message is at most 64 KiB; a bigger one
closes the socket.

A socket streams one **thread** at a time, the one its last `hello` named. Every `thread` field
is optional where shown so: none means the main thread, thread 1, so a page that knows nothing of
threads talks to the main thread as before, and never gets a thread message. A `hello` that names
a thread that does not exist is refused with `thread_refused`, and the socket streams no thread
until the next `hello`; the thread list and the meter (`usage`) still follow.

From the page:

| `type` | Fields | Meaning |
| --- | --- | --- |
| `hello` | `last_seq`, optional `log_id`, optional `thread` | Start streaming `thread`, or the main thread without one: the entries after `last_seq`, then live ones. A different `log_id` gets the whole log. A new `hello` on the same socket switches the thread streamed. A `hello` that names a thread also subscribes the socket to the thread list (`threads`). |
| `send` | `text`, optional `thread`, optional `attachments` | A message to the thread's agent. `attachments` lists the ids of at most 10 uploads of `POST /ws/attachments`; the message may then have no text. Refused with a notice while a turn runs, and with `thread_refused` when the thread is archived, or when an upload is unknown or was sent already. |
| `send_with_receipt` | `client_id`, `thread`, `log_id`, `last_seq`, `text`, optional `attachments` | Like `send`, only for the thread this socket streams, at its last seen log and sequence number. Requires `send_receipts: true` in the latest `hello`. The node returns `sent` or `thread_refused` with the same thread and client id. A stale cursor or a busy thread is refused. The `client_id` follows the format of `create` but only correlates the reply. |
| `send_on_model` | `client_id`, `thread`, `provider`, `model`, `text`, optional `attachments` | Send on a model offered by the existing provider, on the owner chat this socket streams in developer mode. The provider must match the thread, not change it. The thread must have `can_choose_model` and no running turn. Files follow `send`. The node returns `sent_on_model` or `thread_refused` with the same identifiers. The `client_id` follows the format of `create` but only correlates the reply: never retry automatically after a lost socket. |
| `cancel` | optional `thread` | Stop the thread's running turn, or its wait for an agent, and cancel the requests it asked that are still open. |
| `answer` | `id`, `response` | Answer the request `id`. `response` is tagged by `type`: `form` with `values` (each question's key to `{ "selected": [labels], "other"?, "note"? }`), `decline`, or `permission` with `choice`, the id of one of a permission card's options. The first answer wins. Request ids are global: a page answers a card of any thread. A late card's answer (a thread's question or secret whose asker no longer waits: Fronde restarted, or the call was cut) then also reaches that thread's agent as a `user` entry in its thread (see [Late answers](../explanation/requests.md#late-answers)). |
| `create` | `client_id`, `text`, optional `provider`, optional `model`, optional `attachments` | Start a thread with its first message `text`, so that no thread is ever empty. `attachments` is as in `send`; an unavailable upload makes no thread. Its title is the message's first 60 characters, on one line, without hidden characters, or the first file's name for a message without text. `client_id` (1 to 64 letters, digits, `-` or `_`) is the page's own: the same `client_id` again (a retry after a lost reply) gets the thread the first one made without sending `text` again, while that thread is not archived. `provider` and `model` are ids from the `providers` of `threads`. Without `provider`, the thread runs on the default provider (the first in `providers`). Without `model`, it runs on the account's `model` for an OpenCode account that names one, else on the agent's default model. A provider that is not configured or has no account, a model that the provider's agent does not offer, and a model for a provider whose agent never started are refused with `thread_refused`. Antigravity is accepted, because your message starts the turn. |
| `rename` | `thread`, `title` | Rename a thread. `title` is trimmed and must be 1 to 80 characters on one line, without controls, bidi controls or other hidden characters; an archived thread is not renamed. |
| `archive` | `thread`, `archived` | Archive the thread (its turn stopped, its agent let go) or bring it back. An archived thread is read-only: streamed, but refusing messages and renames. The main thread is never archived. |
| `organize` | `thread`, `change` | Pin, snooze, settle or mark the thread unread. `change` is tagged by `type`: `pin`, `unpin`, `snooze` with `until` (an RFC 3339 time in the future, at most 365 days ahead), `unsnooze`, `settle`, `unsettle`, `mark_unread` or `mark_read`. A snooze and a settle replace each other. An archived thread takes `mark_read` only. The change applies at once and the new `threads` list follows (see [Thread states](../explanation/threads.md#thread-states)). |

From the server:

| `type` | Fields | Meaning |
| --- | --- | --- |
| `hello` | `log_id`, `last_seq`, `user`, optional `thread`, optional `no_sign_in`, optional `simple`, optional `attachment_size`, optional `send_receipts` | The answer to the page's `hello`, before any entry. `user` is `[data] user`: a closed card names who answered only when it was someone else. `thread` repeats the thread the page named; the entries that follow are its. `no_sign_in` is `true` with `[web] auth = "none"`: the page then shows no *Se déconnecter*. `simple` is `true` with `[web] mode = "simple"`: the page then shows the [simple mode](../how-to/use-simple-mode.md). `attachment_size` is `[web] attachment_size` in bytes. |
| `entry` | `seq`, `at`, `event` | One numbered, timestamped event of the thread streamed: a user message (`user`: `text`, optional `by` naming who wrote it when it was not the page's user, such as a parent thread for a sub-agent's task, and optional `attachments`, each `{ id, name, media_type, size }`), an assistant text chunk, a tool call, a permission request or answer from before permissions were cards (kept so old logs replay), a request to the user (`request`: `id`, `card` of kind `permission`, `form` or `secret`, optional `from`) or its end (`request_closed`: `id`, `outcome`, optional `by`; a card the thread's agent asked closes before its turn's end, except a proposal card, which can remain open after it), a background proposal review start (`proposal_review`), the end of a turn, or a notice (among them « En attente : d'autres conversations utilisent l'agent. » when a message waits for an agent, « Ta réponse partira à l'agent à la fin du tour en cours. » when a late answer waits for the running turn, and « Conversation archivée : ta réponse arrivée après coup ne partira pas à l'agent. » when an archive drops one). A late answer shows as a `user` entry without `by`: « Réponse à ta question « … » : … » or « Secret enregistré : … ». |
| `refused` | `id`, `reason` | The page's answer to the request `id` was refused, and the request did not change: it is closed already, or the answer does not fit the card (`reason` says what to fix, in French). Sent to that page only; never logged. |
| `threads` | `threads`, optional `providers` | Every thread, archived ones included, oldest first, each `{ id, title, parent?, status, open_requests, updated_at, archived?, pinned?, snoozed_until?, settled?, unread?, provider, model?, can_choose_model? }`: `provider` is the id of the provider whose agent runs the thread, `model` the model it was given, none when it names none: an OpenCode account's `model` then applies at each start, else the agent's default. `providers` lists what a `create` may name: each provider with an account, the default one first, as `{ id, name, models }`, `models` being the `{ id, name }` that its agent offered when it last started, empty before it started once. `snoozed_until` is the time at which a snoozed thread is active again, and `unread` is `true` from a `mark_unread` until a `mark_read`. Sent after a `hello` that named a thread, then whenever the list changes: a thread made, renamed, organised or archived, a turn started, queued or ended, a card opened or closed. `status` is `idle` (no turn yet), `queued` (waiting for an agent), `running`, or how the last turn ended: `done`, `failed` or `cancelled`. `open_requests` counts the cards waiting for an answer: the « Attend ta réponse » badge, the tray's other threads and, with the open cards of the thread shown, the tab's title « (N) Fronde ». `updated_at` is the thread's newest entry or last change. |
| `created` | `client_id`, `thread` | The thread a `create` made. Its first message and any attached uploads are committed together with the thread, and the turn starts or queues before this reply. The page says `hello` to stream it. Losing the socket does not stop the turn or send the first message again. A node restart may interrupt the turn, but leaves the saved message in the thread. |
| `sent` | `client_id`, `thread`, `log_id`, `seq` | The node saved the plain message and its attachments at exactly `last_seq + 1` in that log. If another entry wins the race, the node refuses the send without claiming the files. A gap in a receipt leaves the draft unconfirmed. The page waits for the saved entry before it can send again. The provider may not have received the prompt yet. |
| `sent_on_model` | `client_id`, `thread`, `log_id`, `seq` | The node recorded the message at `seq` in that log. The page waits for this entry before it can send again. Before the prompt goes out, the agent must confirm the new model. A failed switch produces a notice and a refused turn, not a prompt on a fallback model. A confirmed model stays on the thread. |
| `thread_refused` | optional `thread`, optional `client_id`, `reason` | A thread message was refused, for this page only, naming the thread as the message did (none for one that named none): « Conversation introuvable. » for a thread that does not exist, the thread is archived, the main thread cannot be archived (« La conversation principale ne s'archive pas. »), the title or `client_id` is not valid, or a `create` names a provider that is not configured or has no account, a model that its agent does not offer, or a model before its agent started once, an archived thread cannot be organised, or a snooze time is not valid (`reason` is French). |
| `usage` | `reserve`, `usage`, `accounts?` | Quota and activity for the subscription meter. `usage` holds one reading per account read so far, with the defaults' readings first, each `{ account, known_since, windows }` (`account` the account's name), a window `{ kind, used?, status?, resets_at?, as_of }` (`kind` `session`, `weekly`, `weekly_model:<m>`, `extra` or `other:<id>`; `used` a fraction from 0 to 1; `status` `allowed`, `warning` or `rejected`); `reserve` is `[threads] reserve` in percent. The optional `accounts` array lists every configured account as `{ account, provider, running, idle, queued }`. Sent after each `hello` and when a reading or a count changes if at least one account is configured. |

A `team_result` entry records the final review status of a task with a kind. Its `reviewed`
field is true when the changes passed review. The optional `replacement` field carries a
different answer from a retry. The socket sends empty `text` in `team_result` and empty
`summary` in `child_ended`. The parent receives the detailed result.

A `team_follow_up` entry contains the follow-up `thread` number.

### The first message and its turn

1. Sending `create` does not confirm receipt. Until the node replies, the page keeps the
   original text, upload ids and model choice. On reconnect it repeats that request once on
   the new socket with the same `client_id`.
2. Only `created` with that id confirms the save. A matching `thread_refused` instead leaves
   the draft editable and stops automatic retries. Neither a thread list nor a log entry
   acknowledges a request. Only `create` is retried automatically.
3. In the thread's log, `user` opens a turn. It can still be queued: neither `user` nor
   `created` means the provider has received the prompt. The page waits for the thread's
   latest `hello` and all entries through its `last_seq` before allowing another message or
   Stop. The page asks for one stream at a time; when navigation is faster than a reply,
   it asks for the last selected thread next.
4. A `turn_ended` entry records the outcome. A provider refusal (`refused`) or Stop
   (`cancelled`) ends a saved turn, unlike a refusal to create the thread. After a restart
   the node closes an interrupted turn with a notice and `error`, keeping the saved message.

For later messages, the page keeps the draft until a matching `sent` or `sent_on_model`
arrives. A matching refusal leaves the draft editable. If the socket drops first, or no
receipt arrives within 30 seconds, the page reconnects without resending the message. An
older node without `send_receipts` gets one ordinary `send` with no `client_id`. In either
case the page asks the user to check the conversation: identical text does not prove which
page sent it.

When the socket drops, the page reconnects after 1 second, doubling the wait up to 30 seconds,
and at once when the page becomes visible again. It sends its last `seq`, so nothing is shown
twice and nothing is missed.
