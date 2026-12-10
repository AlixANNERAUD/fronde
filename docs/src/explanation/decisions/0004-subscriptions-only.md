# 0004. Subscriptions only

Status: Accepted (2026-12-08), amended for OpenCode accounts by
[decision 0027](0027-opencode-provider.md) (proposed)

## Context

Providers sell two ways to run their product: a subscription through the official client, and
pay-as-you-go API keys. Fronde drives the official clients, so it must pick one way to sign in.

## Decision

Agents run on the person's own subscriptions (Claude, Codex) through ACP. Fronde never uses
pay-as-you-go API keys, and there is no `api_key` account kind. Every account is a subscription
signed in through the official client.

## Consequences

Good: one account kind, and usage readings that match the limits the person already knows. Bad:
each person needs their own subscription, and an exhausted subscription leaves no fallback.
