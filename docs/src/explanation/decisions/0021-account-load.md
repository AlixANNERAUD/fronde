# 0021. Load balancing between accounts

Status: Accepted (2026-12-08)

## Context

A node can have several subscription accounts. The quota and number of agents can vary by
account. A caller needs both values to choose an account for a new task.

## Decision

Combine the latest quota reading for each account with its live agent counts. Count connected
agents in a turn as running and connected agents between turns as idle. Count turns waiting for
a pool slot as queued. Publish these values through `threads_list`, `fronde accounts` and the
chat's subscription meter. Show the live counts before the first quota reading arrives.

Allow `threads_start` to select an account of the requested provider. Without a selection,
use the parent's account on the same provider. Apply the reserve and daily limits to the
account that runs the task.

## Consequences

The caller selects the account. The pool limits the total number of connected agents across
all accounts. Fronde calculates the counts in memory. Quota readings can be unknown.

Codex provider support is on a separate branch. This change has no dependency on that branch.
Codex quota readings will come later from `account/rateLimits/read` in `codex app-server`.
