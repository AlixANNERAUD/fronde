# 0023. fronde-central

Status: Accepted (2026-12-08), amended (2026-12-10): an origin for each node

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
- The node router answers relayed requests without a change, so the chat, files and the browser
  extension's socket need no new frame type.
- Each node serves its own interface files. The central has no interface files, so the
  interface and the node always have the same version.

**Two modes.** The central serves its nodes in one of two ways:

- Without `[server] node_domain`, all the nodes of a person share the origin of the central.
- With `node_domain`, each node has an origin of its own, `https://<node id>.<node_domain>`.

The first mode needs one host name and one certificate. It stays the default, so that an existing
central does not change.

**Choice of the node (shared origin).** The cookie `fronde_node` names the node that the browser
shows. The person sets it on the central's page. All tabs use that choice for new requests. An
open chat displays its current node until the tab reloads or its connection closes.

Only the absence of the cookie lets the central choose the person's sole node. An empty,
unrecognized or repeated choice leads back to *Mes machines*. The central leaves the choice
in place until the person selects a node: clearing it could send a retry from an open tab to
the remaining node instead of the one the person removed.

**Paths (shared origin).** The central's own pages are under `/central/`, and the node endpoints
are under `/node/`. The chat uses `/sign-in` to return to the sign-in form. The central sends the
other paths to the chosen node's web router. One exception is `/sw.js`, which gets `404`: the
service worker of a node would answer pages from its cache and hide the central's redirects.

**Offline node.** A request to a node that is not connected gets `503` at once. The central
queues nothing.

**What a node cannot do in a browser (shared origin).** The pages of every node of a person share
the origin of the central. So the central removes `Set-Cookie`, `Clear-Site-Data` and
`Service-Worker-Allowed` from each relayed response, and answers `404` to a request for the script
of a service worker. The pages of one node can use the sign-in of the person on the central: open
another node and act there as the person, or pair and remove nodes. A person with this mode must
trust each of their nodes as much as the others.

**An origin for each node.** With `node_domain`, the browser separates the nodes from each other
and from the central's pages:

- The central serves two kinds of host: `<node_domain>` for its own pages and the node endpoints,
  and `<node id>.<node_domain>` for one node. It refuses every other host with `421`. A node
  identifier is a random UUID, and only its canonical form names a host.
- The sign-in cookie is `__Host-fronde_central`. A browser accepts a `__Host-` cookie only with
  `Secure`, `Path=/` and no `Domain`, so a page on a subdomain cannot set it for the central's
  host. The central refuses a request that has two cookies of this name.
- *Ouvrir* makes a hand-over token for the person and the node. It is valid for 60 seconds and
  works once. The central redirects the browser to `/central/enter` on the origin of the node.
  The origin takes the token only from a same-site navigation (`Sec-Fetch-Site`), so that a link
  that another site or an application holds cannot sign a browser in to a node of its sender.
- The origin of the node gets its own cookie, `__Host-fronde_node_session`: a random value for
  that person and that node. `central.db` holds its digest in `node_sessions`.
- A sign-out ends the node sessions of every browser of the person. A removal ends the sessions
  of the node. A new password ends the sessions of the person: each session holds a digest of the
  sign-in that made it.
- The origin of a node relays only to that node, and only with its own cookie. A request there
  that changes something, or that has an `Origin`, must come from that origin. This is necessary:
  all these hosts are one site for the browser, so `SameSite` cookies go from one to another.
- A request without a session goes to `/sign-in`, which leads to the central's page. A WebSocket
  closes with code 4401. A node identifier that is not the person's gets `404` on the central's
  page, as an identifier that no node has.
- The origin of a node gets the node's service worker and `Service-Worker-Allowed`, so that the
  chat installs as an app. The interface keeps `/sign-in` out of its cache.
- The central still removes `Set-Cookie` and `Clear-Site-Data`. No page of a relayed node needs a
  cookie from the node: the central signs the person in. A `Set-Cookie` with a `Domain` would
  reach the other hosts, and `Clear-Site-Data` can clear the cookies of the whole domain.

We did not choose a stateless cookie for a node, as for the central. A sign-out must end the
sessions on origins that the central's page cannot reach.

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
- The central stores no conversation content. With a shared origin, it stores no session.
- With `node_domain`, a node cannot use the central's sign-in or another node, and its chat
  installs as an app.

Bad:

- The data has two layers of framing: HTTP/2 frames inside WebSocket messages.
- The central's own pages are plain HTML forms, apart from the interface.
- With a shared origin, one cookie chooses the node for every tab of a browser.
- The central sees all the traffic in memory, because it terminates the person's connection.
- One pending sign-in attempt blocks other sign-ins, as in ADR 0003.
- With a shared origin, the interface has no offline copy through the central: each page load
  reaches the central and its node.

Bad with `node_domain`:

- It needs wildcard DNS and a wildcard certificate, so the TLS proxy holds a DNS API token.
- The nodes and the central stay one site for the browser. A page of a node can set cookies for
  the whole domain. They reach the central, which does not read them, and the other nodes. It can
  also fill the cookie store of the domain, which signs the person out or makes requests too
  large. It can send a request to another node that has no `Origin`, such as the load of an
  image, with that node's cookie. It cannot read the answer.
- The browser can run the pages of these hosts in one process, because they are one site.
- Another site under the same registrable domain is also the same site. A page there can hand a
  visitor's browser over to a node of its author, if the author has an account on the central.
- A node identifier is visible in DNS queries and in TLS handshakes. It is not a secret: a node
  opens only with a session.
- A sign-out in one browser ends the node sessions in the person's other browsers. Those browsers
  open their nodes again from the central's page.
- A node session ends 30 days after its last visit, whatever the age of the central's sign-in.
- A service worker stays in the browser after a removal. It can still show the cached page files.
  The chat then goes to the central's page.
- A node must use the host name `node_domain` in the routes of its link.
