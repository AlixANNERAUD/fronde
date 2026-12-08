# 0006. Nodes connect outbound to the central

Status: Accepted (2026-12-08)

## Context

A node often runs behind NAT (network address translation), on a laptop or at home, where no
inbound port can be opened.

## Decision

A node connects outbound to the central over a WebSocket. A node behind NAT therefore opens no
port and needs no tunnel.

## Consequences

Good: no router configuration, no tunnel dependency, and one code path for hosted and remote
nodes. Bad: the central must be reachable, and while it is down a remote node cannot be reached
through it.
