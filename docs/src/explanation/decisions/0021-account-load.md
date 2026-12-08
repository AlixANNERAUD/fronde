# 0021. Load balancing between accounts

Status: Accepted (2026-12-08)

## Context

A node can have several subscription accounts. The quota and number of agent processes can
vary by account. A caller needs both values to choose an account for a new task.

## Decision

Combine the latest quota reading for each account with its live activity. Count active turns
as running, including during connection startup. Count agent processes that stay connected
between turns as idle. Count turns waiting for a pool slot as queued. Publish these values
through `threads_list`, `fronde accounts` and the chat's subscription meter. Show the live
counts before the first quota reading arrives.

Use the `account` argument of `threads_start` to select an account of the requested provider.
If the caller omits it, use the parent's account on the same provider. Apply the reserve and
daily limits to the chosen account.

## Consequences

The counts advise the caller's choice. One pool limits agent processes across all accounts.
The slot reserved for user threads follows [decision 0013](0013-kept-agent-slot.md).
Fronde calculates the counts in memory. Quota readings can be unknown.
