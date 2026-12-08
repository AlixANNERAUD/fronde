# 0001. Two binaries

Status: Accepted (2026-12-08)

## Context

Fronde grew as one binary that served several people from one process. Concurrency and
multi-tenancy then lived inside the node, and every person shared one database writer and one
set of agent processes.

## Decision

Fronde ships two binaries in one workspace, sharing one protocol crate:

- `fronde` is the node. It serves exactly one person. It connects outbound to a central, or runs
  alone with a local interface.
- `fronde-central` runs on one server. It signs people in, relays traffic, sends push
  notifications, hosts one node process per person, and serves the web interface files. It runs
  no agents and holds no conversations.

Each person, including each family member, gets their own node.

## Consequences

Good: multi-tenancy stays out of the node, a node has one owner and one database writer, and a
bug in the central cannot mix two people's conversations. Bad: two binaries to build, deploy and
keep in step, and the central becomes a relay that every remote node depends on.
