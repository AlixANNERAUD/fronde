# 0007. React progressive web app

Status: Accepted (2026-12-08)

## Context

The web interface is a Dioxus application in `crates/web`, with its logic in `crates/client`.

## Decision

The web interface becomes a React and TypeScript progressive web app, served by the node, with
types generated from the Rust protocol types. The Dioxus interface (`crates/web`,
`crates/client`) is removed once the new one reaches parity.

## Consequences

Good: one modern stack for the chat, push notifications and reports, and types that cannot drift
from the server. Bad: two interfaces coexist until parity, and the migration is a large change.
