# 0012. Agents use their provider's native tools and home files

Status: Accepted (2026-12-08)

## Context

Before this decision, Fronde turned off the built-in tools of Claude Code. The agent had only the
hub's tools, web search and web fetch. Fronde gave the person's memory to the agent through the
hub's MCP `instructions`. The agent could not run a script, edit a file or loop over many tool
calls. The reference use cases need these actions: one task can make hundreds of calls to an
accounting tool or a document archive.

## Decision

The agent gets the shell, file, search, web, task list and skill tools of its provider. Fronde
allows them before the first call, so they open no card.

The sub-agent tool of the provider stays off. The agent starts sub-agents with `threads_start`, so
the agent pool, the reserve and the account rules apply to them.

At each agent start, Fronde writes these files into the home of the thread:

- `USER.md` and `MEMORY.md`, in the instruction file of the provider (`.claude/CLAUDE.md` for
  Claude Code);
- a copy of `<data>/skills`, in the skill directory of the provider (`.claude/skills`);
- the Python module `fronde.py`.

Fronde also deletes the settings files that the agent can write (`.claude/settings.json` and
`.claude/settings.local.json`). Claude Code reads the home with `settingSources: ["user"]`.

The persona goes to the agent only as the session system prompt. The memory goes to the agent of
a thread only through the home file. The hub still puts the memory in its MCP `instructions` for
outside clients.

The `fronde` client is on the `PATH` of the agent, after the other directories. `FRONDE_URL` and
`FRONDE_HUB_TOKEN` let the client act as the thread.

A test on 2026-12-08 confirmed that Claude Code loads the home files. Marker files in a fresh home
reached the system prompt that Claude Code sent to a local fake server.

## Consequences

Good: the agent can do long tasks with scripts, and one shell command can make many tool calls.
Each text reaches the agent once. Edits that the agent makes to its home files do not persist,
because Fronde writes them again at each start.

Bad: the shell can read the sign-in token of the agent and its hub token, and the web tools can
send them out. On Linux, Fronde confinement limits the files that the shell can write. On macOS
and Windows, the agent has no confinement, so the shell can read every file of the user. Write
safety for outside services comes from the gateway (phase 4), not from cards on shell commands.
