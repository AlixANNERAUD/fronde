# 0011. WebAssembly components are frozen

Status: Accepted (2026-12-08)

## Context

Fronde runs tool components as WebAssembly behind the `fronde:component` v0.1 interface, and one
of them is the calendar.

## Decision

The WebAssembly component path is frozen. The existing `fronde:component` v0.1 interface and the
shipped components keep working, but no new work goes into that path.

## Consequences

Good: a released interface stays stable, and there is no second component path to maintain. Bad:
new integrations must use another kind of tool source.
