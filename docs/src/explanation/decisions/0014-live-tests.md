# 0014. Live tests use the owner's subscriptions, by hand only

Status: Accepted (2026-12-08)

## Context

Automatic tests use fake agents and fake servers. They do not touch a real model, a real calendar
or a provider account. Some behaviour can only be checked with the real client: what Claude Code
loads from its home, the shell tool titles of the adapter, and a sign-in to a provider.

## Decision

The owner allows live tests on the owner's subscriptions, for tests only. Live tests are marked
`#[ignore]` and run only by hand (`crates/server/tests/live.rs`). They read a sign-in token from
the environment. The token is never printed and never written to the repository. When a live check
needs no model, a local fake API server is used instead (as for the check of the home files).

## Consequences

Good: changes to the agent setup are checked against the real client before they are pushed.

Bad: a live run uses quota of the subscription, and its result can change when the provider
changes its client.
