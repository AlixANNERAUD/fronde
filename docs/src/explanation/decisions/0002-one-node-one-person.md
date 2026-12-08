# 0002. One node serves one person

Status: Accepted (2026-12-08)

## Context

The node once carried multi-user code: a users table in the configuration, member gating,
per-person home conversations and thread reassignment, and accounts shared between people.

## Decision

A node serves exactly one person, who is its owner and its only admin. The in-node multi-user
code is removed. Thread 1 is the home conversation again. One person may hold several accounts
of one provider on their node, with one marked `default = true` per provider.

## Consequences

Good: the node keeps one owner, one writer and one home, so much of the multi-user code goes
away. Bad: a household needs one node process per person, which the central starts and keeps
running.
