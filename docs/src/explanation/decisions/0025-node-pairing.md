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
connexions* or with `fronde pair code`. A node refuses to pair with itself.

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
token is valid on each route. A node stops a link only when each of its routes refuses the
token: one address can belong to another machine for a time.

**Plain HTTP.** A route uses HTTPS. It can use HTTP when its host is on loopback or in a local
network: a private, link-local or shared address (such as the addresses of Tailscale), or a name
without a dot or ending in `.local` or `.lan`. A node serves plain HTTP, and most local and VPN
addresses have no certificate. On such a route, the traffic is private only if the network is.

**Open a machine.** The page *Mes connexions* lists the paired machines. *Ouvrir* sets the
cookie `fronde_peer`, as the central sets `fronde_node`. With this cookie, the node relays the
requests of its web interface from its signed-in browser to that machine, WebSockets included.
`/mcp`, the service gateway, `/node/pair`, `/node/ws` and `/auth/machines/local` stay its own.
The last one removes the cookie, and the relayed interface shows a link to it. A node never relays without the cookie, unlike a central
with one node. While a machine is open, `/sw.js` gets `404`, and the page unregisters the
service worker of the local node before it opens a machine: a service worker would answer with
the files of one node in front of the other.

**Removal and versions.** The rules of ADR 0023 apply. A removal closes the connection and the
relayed browser sockets. A node refuses a machine with another protocol version.

**What a paired machine can do.** The node that accepts the link is the HTTP/2 client. The
paired machine cannot send a request on this connection, and its token opens nothing else. The
node that accepts does not call the tools of the paired machine: it relays only the web
interface, not `/mcp`. Delegation between nodes is outside this decision. However, the web
interface carries trust in both directions:

- The node that accepts acts as the owner of the paired machine, as a central does.
- The browser runs the interface of the paired machine on the origin of the node that accepts.
  A paired machine that an attacker controls can therefore act as the owner on that node while
  the owner has it open.

Pair only machines that you trust as much as the node that accepts them.

## Consequences

Good:

- Two machines work together without a central.
- One implementation of the pairing and the relay serves the central and the nodes.
- A laptop reaches its target on the local network at home, and by the public address outside.

Bad:

- The node that accepts must be reachable by the others: it listens on a network address, or a
  reverse proxy is in front of it.
- The route in use changes only at a new connection.
- A change of the routes needs a restart of the node, as each change of its configuration.
- A machine opened through a node cannot open a third machine: there is no chain of relays.
