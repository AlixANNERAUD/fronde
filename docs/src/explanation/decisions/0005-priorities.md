# 0005. Priorities

Status: Accepted (2026-12-08)

## Context

Every feature request competes with the size of the codebase, and security work competes with
both.

## Decision

Work in this order: simplicity first, then capability and user experience, then security. Cheap
protections that already exist stay. No mechanism is added for security alone. When a change can
delete code instead of adding it, prefer deleting.

## Consequences

Good: the codebase stays small and changes stay reviewable. Bad: hardening that costs code is
deferred, so protection rests on the cheap mechanisms that already exist.
