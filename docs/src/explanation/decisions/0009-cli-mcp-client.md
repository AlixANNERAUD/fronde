# 0009. The command-line client speaks MCP

Status: Accepted (2026-12-08)

## Context

Agents with a shell need to call Fronde's tools from scripts, not only through the chat.

## Decision

The command-line client `fronde` is an MCP client of the hub's `/mcp` endpoint, not a new HTTP
API. The Python module `fronde` runs it through `subprocess`. Agents get shell and file tools
and call Fronde tools from scripts.

## Consequences

Good: one protocol serves the chat, outside clients and scripts, so there is no second API to
keep in step. Bad: script calls go through a subprocess and the MCP endpoint, which is slower
than a direct call.
