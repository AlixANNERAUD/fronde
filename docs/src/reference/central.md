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

### `[data]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | path | required | The directory of `central.db`. A relative path is read from the directory of the configuration file. The central makes the directory private (0700). |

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

| Path | Method | Use |
| --- | --- | --- |
| `/central/sign-in` | GET, POST | The sign-in form: name and password. A wrong attempt waits one second. The central checks one attempt at a time; another attempt during that time gets *Une autre connexion est en cours de vérification*. |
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
| every other path | any | Sent to the person's node, WebSockets included. Without the sign-in cookie, a page goes to `/central/sign-in`, and a WebSocket closes with code 4401. Without a node, a page goes to `/central/`. A node that is not connected gets `503`. |

The central removes `Set-Cookie`, `Clear-Site-Data` and `Service-Worker-Allowed` from the
responses of the nodes.
All the nodes of a person share the origin of the central: see the open point of
[ADR 0023](../explanation/decisions/0023-fronde-central.md).

The forms are refused with `403` when their `Origin` is not the central's host (and, with
`secure_cookie`, not https).

### Cookies

| Cookie | Holds | Browser lifetime |
| --- | --- | --- |
| `fronde_central` | `<name>.<HMAC-SHA256 of the name, keyed with the person's password hash>` | 30 days, renewed by the machine list and forwarded responses |
| `fronde_node` | The identifier of the node that the browser shows | 1 year |

The central stores no session. A new password invalidates the previous sign-in cookie. The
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

To back up, stop the central and copy the data directory, or use
`sqlite3 central.db ".backup /path/to/central.db"`.
