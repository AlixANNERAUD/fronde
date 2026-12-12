# Central

`fronde-central` signs people in and relays their browsers to their nodes (see
[Set up a central](../how-to/set-up-a-central.md) and
[ADR 0023](../explanation/decisions/0023-fronde-central.md)).

## Configuration

One strict TOML file. An unknown key is an error. The file holds no secret.

### `[server]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `listen` | address | required | The address for browsers and nodes, such as `127.0.0.1:8485`. |
| `secure_cookie` | boolean | `false` | Mark the cookies `Secure`, and accept forms only from https pages of the central. Set it to `true` when the central is served over https. Required if `listen` is outside loopback. |
| `node_domain` | host name | none | The host name of the central, such as `fronde.example.org`. When it is set, each node has the origin `https://<node id>.<node_domain>` (see [Node origins](#node-origins)). Give no scheme, port, path or IP address. It needs `secure_cookie = true`. |

### `[data]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | required | The directory of `central.db`. A relative path is read from the directory of the configuration file. The central makes the directory private (0700). |

### OpenID Connect

The optional `[oidc]` section adds a second sign-in method for the central only.
It requires `[server] secure_cookie = true` and `node_domain`. See
[Sign in with OpenID Connect](../how-to/sign-in-with-oidc.md).

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `issuer` | URL | required | One exact HTTPS issuer, optionally with a path. The host must differ from the central and all node hosts on every port. No credentials, query or fragment. |
| `client_id` | string | required | ID of the public client. There is no client secret. |
| `public_port` | port | 443 | External HTTPS port, not the listen port. |
| `trusted_audiences` | array of strings | `[]` | Extra audiences the administrator trusts. Multiple audiences require `azp` equal to `client_id`. |
| `[oidc.subjects]` | table | required | At least one exact, case-sensitive subject at this issuer mapped to a local name. A subject has 1 to 255 ASCII characters. |

The provider must publish OpenID discovery metadata at
`<issuer>/.well-known/openid-configuration` with code flow, S256 PKCE and RS256. The authorization,
token and key endpoints must share the issuer's HTTPS origin and have no credentials, query or
fragment. The central does not follow redirects on these requests. Successful discovery lasts
until restart. It fetches signing keys at each exchange. An ID token needs a unique signing key
identifier (`kid`), a valid RS256 signature, the exact issuer, the expected client and nonce, and
valid times. Only the `openid` scope is requested. There is no email matching, sign-up or role import.

The central exchanges the single-use authorization code itself. The provider must return an
ID token and a Bearer access token. Neither is stored or forwarded. The resulting sign-in cookie
and password reset rules are the same as for local sign-in. See
[OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html)
and [OAuth 2.0 security best practices](https://www.rfc-editor.org/rfc/rfc9700.html).

## Command line

```text
fronde-central serve --config <file>
fronde-central person add <name> --config <file>
fronde-central person password <name> --config <file>
fronde-central person remove <name> --config <file>
fronde-central person list --config <file>
```

- `serve` starts the central. It locks the data directory (`fronde.lock`), so one central runs
  for each data directory.
- `person add` adds a person and shows their random password once (about 100 bits, such as
  `k7q2a-bcdef-12mnp-qrstv`). A name has 1 to 32 characters: lowercase letters a-z, digits or
  `-`, and it starts with a letter.
- `person password` gives the person a new random password and shows it once. Every browser of
  that person must sign in again for new requests. The central closes the person's open browser
  WebSockets within 20 seconds.
- `person remove` removes the person, their nodes and their pairing codes. A running central
  refuses new requests to their nodes immediately. Within 20 seconds it closes open node
  connections and the browser sockets that relay to them.
- `person list` writes the names, one per line.

These commands write to `central.db` while the central runs. The central reads it at each
request.

## Pages and endpoints

This table is for a central without `node_domain`. [Node origins](#node-origins) gives the
differences.

| Path | Method | Use |
| --- | --- | --- |
| `/central/sign-in` | GET, POST | The sign-in form: name and password. A wrong attempt waits one second. The central checks one attempt at a time; another attempt during that time gets *Une autre connexion est en cours de vérification*. |
| `/central/oidc/start`, `/central/oidc/callback` | POST, GET respectively | Reserved even without OIDC: `404`, never relayed. |
| `/sign-in` | GET | Redirects the chat to the central sign-in form. |
| `/central/` | GET | *Mes machines*: the person's nodes, *Ajouter une machine*, and the password form. |
| `/central/pair` | POST | Makes a pairing code and shows it with the `fronde link` command. |
| `/central/open` | POST | Shows the node `node` in this browser from now on (cookie `fronde_node`). |
| `/central/remove` | POST | Removes the node `node`: its token stops working, its connection closes and the browser sockets that relay to it close. |
| `/central/password` | POST | Changes the password (`current`, `new`, `again`). The new password has at least 10 characters. Every other browser of the person is signed out. |
| `/central/sign-out` | POST | Signs this browser out. |
| `/node/pair` | POST | JSON `{ "code", "node_id", "name", "platform" }`. Answers `{ "token" }`, or `403` with the reason as text. A wrong code waits one second. One attempt is checked at a time, that second included; another one meanwhile gets `429`. |
| `/node/ws` | GET | The node's WebSocket, with `Authorization: Bearer <token>` and `Fronde-Node-Protocol: 1`. A wrong version gets `400` with both versions in the text, and an unknown token gets `401`. |
| `/sw.js` | GET | `404`. The central does not relay the service worker of a node. Each page load reaches the central, so the chat has no offline copy through the central. A request for the script of any other service worker gets `404` too. |
| every other path | any | Sent to the person's node, WebSockets included. Without the sign-in cookie, a page goes to `/central/sign-in`, and a WebSocket closes with code 4401. If the central [cannot choose a node](#cookies), it redirects to `/central/` (`303`). A chosen node that is not connected gets `503`. |

The central removes `Set-Cookie`, `Clear-Site-Data` and `Service-Worker-Allowed` from the
responses of the nodes. All the nodes of a person share the origin of the central.

The forms are refused with `403` when their `Origin` is not the central's host (and, with
`secure_cookie`, not https).

## Node origins

With `[server] node_domain`, the `Host` of a request chooses what answers. The central ignores
the port.

| Host | Answers |
| --- | --- |
| `<node_domain>` | The central's pages and the node endpoints, as above. `/` redirects to `/central/`. No path is relayed: another path gets `404`. |
| `<node id>.<node_domain>` | One node. The identifier is a UUID in its canonical form. |
| any other | `421`. A request with two `Host` headers too. |

`/central/open` redirects to the hand-over on the origin of the node. A node that is not the
person's gets `404`.

On the origin of a node:

| Request | Answer |
| --- | --- |
| `GET /central/enter?token=…` | Uses the hand-over token, sets the session cookie and redirects to `/`. A token is valid for 60 seconds, once, for its node. A wrong token, or a `Sec-Fetch-Site` other than `same-site` or `same-origin`, redirects to the central's page. |
| `/central`, `/central/` | Redirects to the central's page. |
| other paths under `/central/` and `/node/` | `404`. |
| `/sign-in` | A navigation redirects to the central's page. Another request (`Sec-Fetch-Mode`) gets `401`. |
| any other path, without a session of this node | A redirect to `/sign-in`. A WebSocket closes with code 4401. |
| any other path, with the session | Relayed to this node, `/sw.js` included. A WebSocket, a method other than `GET`, `HEAD` and `OPTIONS`, or a request with an `Origin` gets `403` unless the `Origin` is this origin over https. |

The central removes `Set-Cookie` and `Clear-Site-Data` from the responses of the nodes, and keeps
`Service-Worker-Allowed`. It adds `Content-Security-Policy: frame-ancestors 'none'` and keeps the
policy of the node. A request with two cookies of the central's name for that host gets `400`.

With `[oidc]`, on the central's configured HTTPS origin only:

| Request | Answer |
| --- | --- |
| `POST /central/oidc/start` | Same-origin form. Starts one attempt in this browser and redirects to the configured provider. |
| `GET /central/oidc/callback` | Checks the browser cookie and state, consumes the attempt and verifies the identity. Redirects to `/central/` on success or to the sign-in form on failure. |

The central keeps up to 256 attempts in memory, for five minutes each. A new attempt replaces
the browser's previous one. Signing out or signing in by password cancels a pending attempt,
even during the code exchange. A stale or duplicate callback changes no cookies.

### Cookies

With `node_domain`:

| Cookie | Host | Holds | Browser lifetime |
| --- | --- | --- | --- |
| `__Host-fronde_central` | `<node_domain>` | The same value as `fronde_central` below | 30 days, renewed by the machine list |
| `__Host-fronde_node_session` | `<node id>.<node_domain>` | A random value of 256 bits | 30 days, renewed at most once a day by a request |
| `__Host-fronde_oidc` | `<node_domain>` | A random value that binds the attempt to the browser, only with `[oidc]` | 5 minutes, cleared on a matching return or local sign-in or sign-out |

All are `HttpOnly`, `Secure`, `SameSite=Lax`, with `Path=/` and no `Domain`. A sign-out ends the
node sessions of every browser of the person. A removal ends the sessions of the node. A new
password ends the sessions of the person. The central closes the browser sockets of an ended
session as below.

Without `node_domain`:

| Cookie | Holds | Browser lifetime |
| --- | --- | --- |
| `fronde_central` | `<name>.<HMAC-SHA256 of the name, keyed with the person's password hash>` | 30 days, renewed by the machine list and forwarded responses |
| `fronde_node` | The identifier of the node that the browser shows | 1 year |

Without `fronde_node`, the central chooses a node only if the person has exactly one.
With it, the central requires a single value that names one of the person's nodes. An empty,
stale or repeated value sends the browser to `/central/` (`303`), even for a WebSocket handshake.
The central neither forwards the request nor clears the choice.

The central stores no session for these two cookies. A new password invalidates the previous sign-in cookie. The
central keeps both cookies from the nodes. Signing out or changing a password on the central's
page closes the person's open browser sockets. A browser with a valid cookie can reconnect.

## The connection of a node

The binary messages of the node's WebSocket carry one HTTP/2 connection. The central is the
HTTP/2 client, and the node is the server. Each side sends an HTTP/2 ping every 20 seconds, and
closes the connection when the answer does not come within 20 seconds. A browser's WebSocket goes
to the node as an HTTP/2 extended CONNECT stream (RFC 8441).

After a `400` response, the node logs the central's message and waits 30 seconds before it
tries again. After a `401`, the node stops trying and must be linked again.

## `central.db`

| Table | Holds |
| --- | --- |
| `people` | The name, the argon2id hash of the password, and when the person was added. |
| `nodes` | The node's identifier (a UUID the node made), its owner, name and platform, the SHA-256 digest of its token, when it was paired, and when the central last saw its connection. |
| `pairing_codes` | The SHA-256 digest of each code not used yet, its owner, and when it expires. Expired codes are removed when a new code is made. |
| `node_sessions` | With `node_domain`: the SHA-256 digest of each hand-over token or session cookie of a node, its owner and node, the digest of the sign-in that made it, and when it expires. Expired rows are removed when a new token is made. |

For a database-only copy, use `sqlite3 central.db ".backup /path/to/central.db"` from the
data directory. This does not save `central.toml` or any node's data. For a full recovery,
see [Back up and restore Fronde](data-directory.md#back-up-and-restore-fronde).
