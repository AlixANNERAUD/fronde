# 0025. Pairing between two nodes

Status: Proposed (2026-12-10)

## Context

ADR 0023 gives one owner access to a node through `fronde-central`. The central is a server that
the owner runs, usually in a container. Each other machine of the owner has a node: the desktop
application always includes one. An owner with two or three machines does not need a central:
one of their nodes can accept the others. A machine can also be reachable at several addresses,
for example one on the local network, one on a VPN and one public address with HTTPS.

## Decision

**A node accepts links.** A node with `[web]` serves `POST /node/pair` and `GET /node/ws`, with
the protocol of ADR 0023: the same `NODE_PROTOCOL` version, the same one-time code (60 bits,
10 minutes) and the same node token (256 bits). The node keeps only the SHA-256 digests, in
`fronde.db`. A node has no people and no user name: its owner is the owner of the other machines,
and the sign-in of the node protects its pages. The owner makes a code on the page *Mes
connexions* or with `fronde pair code`. A node refuses to pair with itself. A node and a central
check one pairing attempt at a time, and a wrong code waits one second, as a wrong password
does.

**Shared code.** The crate `crates/link` (`fronde-link`) holds what a central and a node share:
the codes and the tokens, the registry of connected machines, and the relay of browser requests
over the HTTP/2 connection. `fronde-central` and `fronde` use it. Each keeps its own database
tables, its own pages and its own sign-in.

**Links.** A node keeps one `[links.<name>]` table for each target, a central or a node. The
table holds the routes of the target and its token. The token of each link is a stored secret
with the name of the link. A node keeps all its links at the same time. A node still reads the
`[central]` table of ADR 0023, as a link with the name `central` and one route.

**Routes.** A route is an address at which a node can reach a target. The routes of a link are
in the order of the owner. At each connection, the node tries the first route first, then the
next one when a route does not answer. So the node returns to an earlier route at its next
connection after that route answers again. The node does not close a connection that works to
test an earlier route. A pairing code is used once, through the first route that answers. The
token is valid on each route. A route that answers `401` to the token does not get it again until
the node restarts. A node stops a link when each of its routes refused the token.

**HTTPS.** A route uses HTTPS. It can use plain HTTP only on loopback (`127.0.0.0/8`, `::1` or
`localhost`), as in ADR 0023. This is also the rule on a local network or a VPN: the route
carries the token and the whole chat. A node serves plain HTTP, so a node that accepts links from
other machines needs a reverse proxy with a certificate that a public authority signed.

**Open a machine.** The page *Mes connexions* lists the paired machines. Each machine has a
browser origin of its own: `<id>.localhost`, with the identifier of the machine, on the listener
of the node that accepts. *Ouvrir* asks that node for the address of this origin with a one-time
token, valid for 60 seconds. The origin exchanges the token for the cookie
`fronde_peer_session`, which holds for this host only and for this machine only. Its value is a
keyed digest with a key of its own, so neither this cookie nor the sign-in cookie of the node is
accepted for the other. The node answers each request for `<id>.localhost` itself or relays it to
that machine, WebSockets included. No such request reaches the pages or the endpoints of the node
that accepts, also with `[web] auth = "none"`. A relayed answer sets and clears no cookie, and
the script of a service worker is not relayed.

The node keeps the sessions in memory. A restart, a sign-out or a new password on the node that
accepts ends all of them.

A machine opens only from a page of the node itself at a loopback address (`localhost`,
`127.0.0.1` or `::1`): `<id>.localhost` names the computer of the browser. Behind a reverse proxy
at another name, a machine would need `<id>.<host>`, with wildcard DNS and TLS. This is not done.

**Removal and versions.** The rules of ADR 0023 apply. A removal closes the connection and the
relayed browser sockets. A node refuses a machine with another protocol version.

**What a paired machine can do.** The node that accepts the link is the HTTP/2 client. The
paired machine cannot send a request on this connection, and its token opens nothing else. The
node that accepts does not call the tools of the paired machine: it relays only the web
interface, not `/mcp`. Delegation between nodes is outside this decision. The pages of an open
machine run on their own origin, so they cannot use the sign-in or the pages of the node that
accepts. In the other direction there is no limit: the node that accepts acts as the owner of the
paired machine, as a central does. Pair a machine only with a node that you trust with it.

**On a central.** `fronde-central` gives each node its own origin when it has `[server]
node_domain` (ADR 0023). Without it, the nodes of a person share one origin.

## Consequences

Good:

- Two machines work together without a central.
- One implementation of the pairing and the relay serves the central and the nodes.
- A laptop reaches its target at one address at home, and at another one outside.

Bad:

- The node that accepts must be reachable by the others over https: a reverse proxy is in front
  of it.
- A node with `secure_cookie = true` accepts a sign-in only on an https page. It then refuses a
  sign-in at `http://localhost`, the only address that opens a machine.
- The route in use changes only at a new connection.
- A change of the routes needs a restart of the node, as each change of its configuration.
- A machine opened through a node cannot open a third machine: there is no chain of relays.
- A machine opens only in a browser on the computer of the node that accepts.
- The browser must resolve `<id>.localhost` to this computer. Chromium and Firefox do.
