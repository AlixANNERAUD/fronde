# Protocol between a node and the browser extension

Version: 3.

The extension connects to the node. The node never connects to the extension. After the extension
authenticates, the node sends requests and the extension answers each one.

## Transport

- The endpoint is `GET <node URL>/ws/browser`, upgraded to a WebSocket. `http` becomes `ws` and
  `https` becomes `wss`. A node URL with a path keeps it: `https://host/fronde` gives
  `wss://host/fronde/ws/browser`.
- The extension accepts an `http` node URL only for a loopback host (`localhost`, `127.0.0.0/8`,
  `::1`). All other node URLs must use `https`.
- Each text frame holds one JSON object with a `type` field. Binary frames are not used.
- A frame is at most 16 MiB. Configure the node to accept frames of that size.
- The browser sends an `Origin` header such as `chrome-extension://<id>` or
  `moz-extension://<uuid>`. The node accepts only an absent `Origin` or one of these extension
  origins. It refuses `null` and web page origins. The pairing code or the device token
  authenticates the extension.
- Both sides ignore unknown fields. Both sides ignore an unknown message type without an `id`.
- An optional field can be absent or `null`.
- Binary data is base64 (standard alphabet, with padding).

## Limits of the protocol

- The extension does not authenticate a node on loopback. A process of this computer that listens
  on the node's port, while the node does not run, receives the device token and can send requests
  for the origins that the person approved.
- The device token is in `storage.local`. The content scripts of the extension can read it. They
  run only in the extension's own tabs, but in the renderer process of a web page.
- Placeholders keep recorded secrets out of the record. They do not hide a secret from the node:
  the extension does not redact the result of a `fetch` or a snapshot, and the node chooses where
  in a request to the same origin a placeholder goes.

## Pairing and connection

### Pair

The node shows a one-time code with four groups of uppercase letters. The person types it in the extension. The extension removes all
spaces, opens the WebSocket and sends:

```json
{"type": "pair", "protocol": 3, "code": "KMQF-TPWD-AJNH-RGCW",
 "device": {"name": "Firefox on Linux", "browser": "firefox", "extension_version": "0.1.0"}}
```

`browser` is `chrome`, `edge` or `firefox`. Zen reports `firefox`.

The node accepts the code once, for a limited time. It answers:

```json
{"type": "paired", "device_id": "d1", "device_token": "<long random string>"}
```

The connection is then authenticated. The extension keeps `device_id` and `device_token` in
`storage.local`. The node stores a hash of the token, not the token.

An extension that is already paired keeps its pairing until the new node sends `paired`. It then
deletes the earlier token, the site permissions, the placeholder values and the record. The
earlier node keeps the device until the person removes it there.

### Take the code from the node's page

This hand-over uses no message. It fills the pairing form, and the person confirms it.

The node's page at `<node URL>/auth/browser/pair` holds the code in this element:

```html
<code id="fronde-pairing-code" data-seconds="600">KMQF-TPWD-AJNH-RGCW</code>
```

`data-seconds` is the lifetime of the code from the load of the page.

When the person opens the extension on a tab, the browser gives the extension access to that tab
only (`activeTab`). The extension reads the element when all of these are true:

- the extension is not paired;
- the path of the tab ends with `/auth/browser/pair`.

The node URL is the address of the tab without that suffix. The page cannot name another address.
The extension refuses a page that changed since the click, a plain `http` address outside this
computer, an expired code and a text that is not a code.

Any site can show such a page. Pairing with it pairs with that site, never with the node of the
person. The popup shows the address, and the person confirms it.

A page that a [central](https://github.com/AlixANNERAUD/fronde/blob/main/docs/src/reference/central.md)
relays holds no such element.

### Hello

On each later connection, the extension sends:

```json
{"type": "hello", "protocol": 3, "device_id": "d1", "device_token": "...",
 "device": {"name": "...", "browser": "firefox", "extension_version": "0.1.0"}}
```

The node answers `{"type": "welcome"}`.

### Refusal

The node answers `pair` or `hello` with a refusal, then closes the connection:

```json
{"type": "refused", "reason": "bad_code", "message": "..."}
```

| `reason` | Meaning | Extension behaviour |
| --- | --- | --- |
| `bad_code` | The code is wrong, used or expired | Shows the error, does not retry |
| `unknown_device` | The device was revoked or never paired | Deletes its token and permissions |
| `unsupported_protocol` | The node does not speak this version | Shows the error, retries every 60 seconds |

### Revocation

- To revoke a connected device, the node sends `{"type": "revoked"}` and closes the connection.
  A device that is not connected gets `refused` with `unknown_device` at its next `hello`.
- The person can revoke from the extension. The extension sends `{"type": "unpair"}` when it is
  connected, then deletes its token and permissions. When it is not connected, the node keeps the
  device until the person removes it on the node.

### Keepalive and reconnection

- The extension sends `{"type": "ping"}` every 20 seconds. The node answers `{"type": "pong"}`.
  The pings also keep the browser from stopping the extension's background page.
- At each ping, the extension closes a connection that received nothing for more than 50 seconds.
- The node treats a device that sent nothing for 60 seconds as not connected.
- After a connection drops, the extension reconnects after 1, 2, 4, 8, 16, 32 and then every
  60 seconds. An alarm also wakes a stopped background page every 30 seconds.
- When a connection drops, the node fails all requests that wait for an answer, and the extension
  discards them. The node sends them again if it still wants them.

## Requests and results

Each request from the node has a string `id`, unique on the connection. The extension sends
exactly one result for each `id`, except after `cancel`. Results can arrive in any order.

```json
{"type": "result", "id": "r1", "ok": true, "value": {}}
{"type": "result", "id": "r1", "ok": false,
 "error": {"code": "origin_not_permitted", "message": "...", "origin": "https://bank.example"}}
```

`value` depends on the request. `origin` is present only for `origin_not_permitted`.

| `code` | Meaning |
| --- | --- |
| `origin_not_permitted` | The person did not allow this origin. Send `permission` first |
| `declined` | The person refused in the extension |
| `no_such_tab` | The tab is closed or the extension did not open it |
| `no_such_element` | No element matches the reference or selector |
| `paused` | The person paused the tab. Ask them to resume it |
| `tab_moved` | The tab left its origin before the action. The page got nothing |
| `timeout` | The action did not finish in time |
| `unknown_placeholder` | No recorded value for a placeholder at this origin |
| `too_large` | The request or the result is over a size limit |
| `invalid_request` | A field is missing or wrong |
| `unsupported` | The extension does not know this request |
| `failed` | Any other error; `message` says what happened |

Some requests wait for the person: `permission`, `sign_in`, `export_cookies`, `request_tab` and
the first `screenshot`. The extension lists them in its popup, shows a number on its icon and sends a
notification. They stay until the person answers or the node sends:

```json
{"type": "cancel", "id": "r1"}
```

`cancel` withdraws a request. The extension sends no result. Use it when the person declines
or when the request is no longer needed.

## Origins and permissions

An origin is `scheme://host[:port]`, for example `https://bank.example`. Only `http` and `https`
are accepted. The extension acts on an origin only when both are true:

1. The person approved this origin in the extension.
2. The browser holds the host permission for it. A host permission covers all ports of a host.

### `permission`

```json
{"type": "permission", "id": "r1", "service": "bank", "origin": "https://bank.example"}
```

One origin per request. The person allows it with one click, which opens the browser's own
permission prompt. Result value: `{"granted": true}`. An origin that is already allowed answers
at once.

## Gateway requests

### `fetch`

```json
{"type": "fetch", "id": "r2", "service": "bank", "method": "POST",
 "url": "https://bank.example/api/transfers",
 "headers": [["content-type", "application/json"]],
 "body": "eyJ9", "max_response_bytes": 1048576, "timeout_ms": 30000}
```

`headers`, `body`, `max_response_bytes` and `timeout_ms` are optional. `timeout_ms` is a whole
number from 1 to 600000, and 60000 by default. The extension runs `fetch` with
`credentials: "include"`, so the browser adds its own cookies.

Request headers:

- The extension drops headers that the browser controls: `cookie`, `host`, `content-length`,
  `connection`, `accept-encoding`, `user-agent`, `keep-alive`, `te`, `trailer`,
  `transfer-encoding`, `upgrade`, `via`, `expect`, `date`, `dnt`, and all names that start with
  `proxy-`, `sec-` or `access-control-request-`.
- The extension sets `origin` and `referer` to the given values. Without an `origin` header, a
  request other than `GET` and `HEAD` carries the origin of `url`.
- When the extension sets `origin` or `referer`, it sends `*`, `^` and `|` of `url`
  percent-encoded.

Result value:

```json
{"status": 200, "url": "https://bank.example/api/transfers",
 "headers": [["content-type", "application/json"]], "body": "eyJ9", "truncated": false}
```

- `url` is the final address after redirects. The extension does not follow a redirect to an
  origin that is not approved: it sends nothing there, and the result is `origin_not_permitted`
  with that origin. Session rules of `declarativeNetRequest` block these hops.
- `set-cookie` is never returned: the browser keeps the cookies.
- `content-encoding`, `content-length` and `transfer-encoding` are removed, because `body` is
  already decoded.
- `body` holds at most `max_response_bytes` bytes (default and maximum 8 MiB). `truncated` is
  true when the response was longer.
- The request body is at most 8 MiB.

### Placeholders

A recorded request replaces secret values with placeholders of the form `{{fronde:<name>}}`, for
example `Bearer {{fronde:authorization}}`. A `fetch` request can use a placeholder in `url`, in a
header value and in a text body. The extension replaces it with the last value that it recorded
under this name for the origin of `url`. A value recorded for one origin is never sent to another
origin. The extension keeps values in memory (`storage.session`) until the browser closes.

A value comes from two places:

- the requests that the browser itself shows to the extension (`webRequest`);
- the bodies that the script in the page reports, only for a request that `webRequest` also saw
  and that goes to the origin of the page.

A page can post a false report. These rules stop it from choosing a value for another site. All
other values are replaced in the record and not kept. So a token that only a response body of
another origin holds has no value until the page sends it.

The extension keeps at most 200 values of at most 16,384 characters each. It drops the oldest
value first.

When no value is known, the result is `unknown_placeholder`. Open the site in a tab with `page`,
let it make its requests, then send the request again.

## Sign-in to a service

### `sign_in`

```json
{"type": "sign_in", "id": "r3", "service": "bank",
 "url": "https://bank.example/login", "origins": ["https://api.bank.example"]}
```

`origins` (optional) lists other origins of the service. The popup shows the request. One click
asks the browser for the permission for the origin of `url` and for `origins`, and opens `url` in
the "Fronde" window. The person signs in and confirms in the popup or on the node's card.
If the person confirms on the node, the node sends the sign-in request identifier:

```json
{"type": "confirm_sign_in", "id": "r3"}
```

The person opens the tab through the popup. The extension ignores any confirmation it receives
before the popup offers the confirmation button. After confirmation,
the extension records the tab and permits page commands. It returns the same result for either
confirmation method: `{"tab": 12, "url": "https://bank.example/accounts"}`. A declined, expired
or cancelled request leaves the sign-in tab unavailable to page commands. Protocol version 2
requires explicit confirmation. Update both the node and the extension. Existing pairings still
work after the update.

## Cookie export

### `export_cookies`

```json
{"type": "export_cookies", "id": "r4", "service": "bank", "origins": ["https://bank.example"]}
```

This is a fallback for work while the browser is closed. One click in the popup asks for the
missing permissions and sends the cookies that these origins receive: those of the host and of its
parent domains, on any path. It sends no cookie of a subdomain, and no `secure` cookie for an
`http` origin.

```json
{"cookies": [{"name": "session", "value": "...", "domain": ".bank.example", "path": "/",
              "secure": true, "http_only": true, "same_site": "lax", "host_only": false,
              "expires": 1798761600}]}
```

`expires` (seconds since 1970) is absent for a session cookie. `same_site` is `strict`, `lax`,
`no_restriction` or `unspecified`.

Limits: a site, a bank in particular, can refuse cookies that come from another IP address or
device. Cookies expire, and the node cannot renew them. Only the default cookie store is read:
not private windows, not Firefox containers.

## Page driving

All page requests have `"type": "page"` and an `action`. A `tab` is a number that the extension
gave. The extension acts only on the tabs that it owns (see [Owned tabs](#owned-tabs)). The
current origin of the tab must be approved. A script that finds the tab on another origin does
nothing, and the result is `tab_moved`.

| `action` | Fields | Result value |
| --- | --- | --- |
| `tabs` | none | `{"tabs": [{"tab", "url", "title", "paused"}]}` |
| `open` | `url` | `{"tab", "url", "title"}` |
| `navigate` | `tab`, `url` | `{"tab", "url", "title"}` |
| `close` | `tab` | `{}`, or `invalid_request` for a tab that the person gave |
| `snapshot` | `tab`, `mode`: `text` or `accessibility` | `{"url", "title", "content", "truncated"}` |
| `click` | `tab`, `ref` or `selector` | `{}` |
| `type` | `tab`, `ref` or `selector`, `text`, `secret` and `origin` (optional), `submit` (optional) | `{}` |
| `wait` | `tab`, `selector` or `text` (optional), `timeout_ms` (optional) | `{}` |
| `screenshot` | `tab` | `{"mime": "image/png", "body"}` |
| `download` | `tab`, and `url`, `ref` or `selector`, `timeout_ms` (optional) | `{"url", "mime", "filename", "body", "truncated"}` |

- `paused` is present, and `true`, only for a paused tab. Its `url` and `title` are then empty.
- `open` and `navigate` wait until the page has loaded, at most 30 seconds.
- An `accessibility` snapshot has one line per element: role, name, state and, for elements that
  accept input, a reference such as `[e7]`. A reference stays valid until the page changes. Use it
  as `ref`. The value of a non-empty password field, or of a field where a secret was typed, is
  shown as `value="***"`. A `text` snapshot is the visible text.
  `content` is at most 200,000 characters.
- `type` replaces the content of the field. `submit` then submits its form, or presses Enter when
  there is no form.
- With `secret: true`, `text` is a secret that the node must not read back, and `origin` is
  required. Neither side logs the message or its value. See [Secrets](#secrets).
- `wait` waits for a CSS selector to match a visible element, or for the page text to contain
  `text`. Without either, it waits for the page to load. The default time limit is 30 seconds.
- `screenshot` captures the visible part of the tab. The first screenshot needs the person: the
  browser only captures tabs with the permission for all sites. The extension asks for it once,
  and still acts only on approved origins.
- `download` with `url` reads that address with the browser's cookies. With `ref` or `selector`
  of a link that has a `download` attribute and a `data:` or `blob:` address, it reads that
  address in the page. With another element, it clicks the element, takes the address of the download that starts, cancels the browser's copy
  and reads the address again. This does not work for a download that answers a form post or that
  can be read only once. It also does not work when a script of the page, not such a link, starts
  a download of a `data:` address in Firefox, or in a page that sends no referrer.
- Page actions reach the top frame only. Frames and closed shadow roots are not visible.

### Owned tabs

The extension records and drives the tabs that it owns, and no other tab. A tab is owned when one
of these is true:

- The extension opened it, for `open` or `sign_in`. These tabs are in one window, in a tab group
  "Fronde" where the browser has tab groups.
- A page of an owned tab opened it during a click of the extension. The browser reports such a tab
  with `webNavigation.onCreatedNavigationTarget`: a link, `window.open` or a form. The extension
  clicks for `click`, for `type` with `submit` and for a `download` of an element. The window
  stays open until 2 seconds after the click itself. For a `download`, the wait for the file
  does not keep it open.
- The person gave it in the popup (see [`request_tab`](#request_tab)). The tab stays where it is.

The browser sends no navigation target for a new tab that the person opens (Ctrl+T), even when
that tab names an owned tab as its opener. So such a tab is not owned.

Limits of the click signal:

- A link that the person opens in a new tab, in the same owned tab and in the same time, is owned.
- A page that opens a tab more than 2 seconds after the click opens a tab that is not owned.
- A click of the extension is not a click of the person. A browser that blocks pop-ups can refuse
  the `window.open` of such a click. A link with `target="_blank"` opens.

The person takes a tab back with **Reprendre la main** in the popup. The extension then deletes
the network record of that tab. It keeps the values behind placeholders until the browser closes. `close` closes only a tab that the extension owns for another reason than
a gift: the person's own tab stays open. An owned tab stays owned when the person navigates it.
Unpairing releases all tabs.

### `request_tab`

```json
{"type": "request_tab", "id": "r6", "from": "Budget", "reason": "Read the invoice of March"}
```

The node asks for the tab that the person looks at. `from` names who asks: the title of a thread,
or the name of a client. `reason` is the agent's own text. The popup shows both, with the title
and the origin of the front tab of the focused window. It offers no other tab. One click asks the
browser for the permission for that origin when it is missing, and gives the tab. Result value:

```json
{"tab": 12, "url": "https://bank.example/invoices/3", "title": "Invoice"}
```

A given origin is then allowed, as after `permission`. A refusal answers `declined`. The node
sends `cancel` when it stops waiting.

The person can also give the front tab without a request, with **Confier cet onglet à Fronde**.
This uses no message with the node: the tab appears in the next `tabs` result. Only an `http` or
`https` page can be given.

### Secrets

A `type` with `secret: true` follows these rules:

- `origin` (`scheme://host[:port]`) is the only origin that gets the value. A tab on another
  origin answers `invalid_request`, and the message says what to ask the person. The extension
  checks the origin again right before the value goes to the page.
- Only `<input type="password">` takes the value. Any other element answers `invalid_request`.
- Later snapshots show the field as `value="***"`.
- The codes `no_such_element`, `no_such_tab`, `paused`, `origin_not_permitted`, `invalid_request`,
  `unsupported` and `tab_moved` prove that nothing was typed. The node uses up a single-use secret
  on any other end, so an extension must not answer one of these codes after it typed.
- From then on, every result that the extension sends replaces the value with
  `{{fronde:secret}}`: strings, base64 `body` fields and error messages. It also replaces the
  value percent-encoded, form-encoded, escaped for JSON or HTML, with either kind of line break,
  and with runs of spaces joined as in a snapshot. A binary body is searched for forms of 4 bytes
  or more only. The values stay in memory (`storage.session`) until the browser closes.
- The extension does not recognise a value that the page transforms, such as base64, a hash or
  another letter case. The page's own JavaScript can read the field.
- A cut text ends with `…` in a snapshot line, and the start of a secret left at a cut is replaced
  too.

Protocol version 3 is required. An older extension ignores unknown fields and would type a secret
without these rules. `request_tab` is part of version 3, which no release had before it.

### Pause

The person can pause each owned tab. This uses no message with the node.

- Every `page` action on a paused tab returns `paused`. So does `requests` with its `tab`.
- The extension records nothing from a paused tab. A `requests` answer for all tabs still holds
  what was recorded before the pause.
- The pause stays when the tab navigates. A tab that becomes owned from a paused tab is paused
  too. The pause ends when the person resumes the tab, gives it again, takes it back or closes
  it.
- A command that already runs can finish. A `wait` and a `download` check the pause again.
- The pause applies to tabs only. It does not stop `fetch` or `export_cookies`, and the node can
  open another tab.

The person sees the state of each tab in a pill on the page (`Fronde observe`, `Fronde agit`,
`En pause`), on the toolbar icon and in the popup. The pill is in a closed shadow root, and its
buttons take trusted clicks only. The page cannot read the pill or resume a tab. It can block the
click, or cover the pill with a modal dialog or a full-screen element. The popup then still works.

## Network record

The extension records the requests of the tabs that it owns, on approved origins. The node
reads the record:

```json
{"type": "requests", "id": "r5", "tab": 12, "after": 0, "limit": 100}
```

`tab` (all tabs when absent), `after` (only records with a larger `seq`, default 0) and `limit`
(default 100) are optional. Result value:

```json
{"records": [{"seq": 41, "tab": 12, "time": 1796745600000, "method": "GET",
              "url": "https://api.bank.example/v1/accounts",
              "request_headers": [["authorization", "Bearer {{fronde:authorization}}"]],
              "request_body": {"text": "...", "truncated": false},
              "status": 200,
              "response_headers": [["content-type", "application/json"]],
              "response_body": {"text": "...", "truncated": false}}],
 "next": 41}
```

Records come oldest first. Send `next` as `after` to read the following records. The answer holds
fewer than `limit` records when they would make the frame too large. A record gets its status and
its response body when they arrive: read again from an earlier `seq` to see a request that was
still running. Fields that are not known are absent.

Sources:

- `webRequest` gives method, URL, request headers, request body, status and response headers, for
  requests to approved origins.
- A script in the page's main world wraps `fetch` and `XMLHttpRequest`. It gives the response
  bodies. The extension puts it only in a page of an approved origin. Such a page can request an
  origin that is not approved: the script reports that request too, with what the page saw.

Placeholders replace:

- the values of `cookie`, `set-cookie`, `authorization` and `proxy-authorization` (the scheme,
  such as `Bearer`, stays);
- the values of headers, query parameters, form fields and JSON members whose name contains
  `token`, `secret`, `password`, `passwd`, `session`, `csrf`, `xsrf`, `apikey`, `api_key`,
  `api-key`, `credential` or `authorization`, or is exactly `pass`, `pwd`, `pin` or `otp`;
- JSON Web Tokens anywhere in a URL or a body. Each token gets its own name, `jwt-` and eight
  hexadecimal characters. A new token gets a new name: read the record again.

Replacement is by name and by shape. A secret under another name stays visible. A JSON member
whose value is a number, such as a PIN, stays visible too.

Limits:

- A body is kept as text, at most 262,144 characters. `truncated` is true when it was longer.
  Binary bodies are absent.
- A request that the wrapper cannot see has no `response_body`: page loads, form posts, requests
  from a service worker or a worker, WebSockets, and requests made before the wrapper started.
- The record holds the last 500 requests, and at most 16 Mi characters in all, in memory. It
  drops the oldest request first. It is lost when the browser stops the extension.
- Data from a page is not trusted: a page can write false entries in its own record. A page can
  also make the browser send a request of its choice to another allowed site, from a tab that the
  extension drives. The extension records it like any other request, values included.
