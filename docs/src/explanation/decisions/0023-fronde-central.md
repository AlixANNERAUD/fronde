# 0023. fronde-central

Status: Accepted (2026-12-08)

## Context

ADR 0001 adds a second binary, `fronde-central`, that signs people in and relays their traffic
to their nodes. ADR 0006 makes each node connect outbound to the central over a WebSocket. The
vision proposes a protocol of application frames on that WebSocket: `open`, `close`, `data`,
`bin`, `fetch`, `body`, `summary` and `notify`. Each new kind of traffic (files, browser
extension, live view) would then need its own frame type, and the central would have to serve
an interface of the same version as every node.

## Decision

**Crate and storage.** The crate `crates/central` (`fronde-central`) holds the central. Its
database is `<data>/central.db`, opened through SeaORM as the node opens `fronde.db`. Its
migrations are in `fronde_migration::central`, and its generated entities are in
`fronde_entity::central`. The binaries share the process hardening in `fronde_db::hardening`.
On Linux this disables core dumps and prevents tracing by other processes of the same user.

**People.** A person has a name and an argon2 password hash. A name has 1 to 32 characters:
lowercase ASCII letters, digits and `-`, and it starts with a letter. The name is the key, and
the central does not rename people. The command line of the server adds, lists and removes
people, and resets a password. A new password is random, and the command shows it once. A person
changes their password on the central's page. There is no admin flag yet: the person with a
shell on the server is the admin.

**Sign-in.** The sign-in form asks for a name and a password. The cookie holds the name and an
HMAC-SHA256 of the name, keyed with the person's password hash. The central stores no session.
A new password makes a new hash, so it signs out every browser of that person. The central
checks one sign-in attempt at a time, and a wrong attempt waits one second, as on a node
(ADR 0003).

**Pairing.** The central makes a one-time code of 60 bits, valid for 10 minutes, and keeps only
its SHA-256 digest. `fronde link <central> --code <code>` sends the code, the node's identifier,
its name and its platform to `POST /node/pair`. The central deletes the code and returns a node
token of 256 bits. It keeps only the SHA-256 digest of the token. The node stores the token as
the stored secret `central`, for the central's origin.

**Transport.** The node opens a WebSocket to `/node/ws` with its token as a bearer token
and the protocol version in the header `Fronde-Node-Protocol`. The binary messages of this
WebSocket carry one HTTP/2 connection. The central is the HTTP/2 client and the node is the
HTTP/2 server:

- The central sends each request of the person's browser as an HTTP/2 request to the node.
- A WebSocket of the browser becomes an HTTP/2 extended CONNECT stream (RFC 8441). The central
  copies its bytes in both directions.
- HTTP/2 pings every 20 seconds keep the connection alive through proxies, and tell the node
  when the connection is dead.
- The node answers with its interface router, as if its owner was signed in on loopback.

We chose this transport over the frame protocol for these reasons:

- HTTP/2 already has streams, flow control and pings. No frame type is new code.
- The node router answers relayed requests without a change, so files, reports and the browser
  extension's socket need no new frame type.
- Each node serves its own interface files. The central has no interface files, so the
  interface and the node always have the same version.

**Choice of the node.** The cookie `fronde_node` names the node that the browser shows. The
person sets it on the central's page. A person with one node needs no cookie. All tabs use that choice for new requests. An open chat displays its current node until
the tab reloads or its connection closes.

**Paths.** The central's own pages are under `/central/`, and the node endpoints are under
`/node/`. The chat uses `/sign-in` to return to the sign-in form. The central sends the other
paths to the chosen node's web router. One exception is `/sw.js`, which gets `404`: the service
worker of a node would answer pages from its cache and hide the central's redirects.

**Offline node.** A request to a node that is not connected gets `503` at once. The central
queues nothing.

**What a node cannot do in a browser.** The pages of every node of a person share the origin of
the central. So the central removes `Set-Cookie`, `Clear-Site-Data` and `Service-Worker-Allowed`
from each relayed response, and answers `404` to a request for the script of a service worker.

**Open point.** The origin is still shared. The pages of one node can use the sign-in of the
person on the central: choose another node with `/central/open` and act there as the person, or
pair and remove nodes. A person must therefore trust each of their nodes as much as the others.
A paired node does not have this limit: it opens each machine on an origin of its own
([ADR 0025](0025-node-pairing.md)). The same needs a host name for each node on the central,
with wildcard DNS and TLS.

**Removal.** When a person removes a node, the central deletes its row, closes its
connection and closes the browser sockets that relay to it. At its next connection the node gets `401`, logs that it must be linked again, and
stops trying.

**Versions.** `fronde_protocol::NODE_PROTOCOL` is the version of this protocol. The central
refuses a node with another version, and its refusal names both versions. The node logs the
message and tries again after 30 seconds, so either side can be updated while the node runs.

**TLS.** The central serves plain HTTP. A reverse proxy in front of it terminates TLS. The node
uses HTTPS for pairing and WSS for its connection outside loopback.

**Later steps.** Hosted nodes (the central starts one node process per person), messages from
the node to the central (`notify`, `summary`) and the relay of the browser extension are outside
this step. When the central serves hosted nodes, filter node responses so their `Set-Cookie`
headers cannot set the central's cookies.

## Consequences

Good:

- The relay is small: one WebSocket, one HTTP/2 connection, and a copy of bytes.
- A new kind of traffic needs no change in the central.
- The central stores no conversation content and no session.

Bad:

- The data has two layers of framing: HTTP/2 frames inside WebSocket messages.
- The central's own pages are plain HTML forms, apart from the interface.
- One cookie chooses the node for every tab of a browser.
- The central sees all the traffic in memory, because it terminates the person's connection.
- One pending sign-in attempt blocks other sign-ins, as in ADR 0003.
- The interface has no offline copy through the central: each page load reaches the central and its node.
