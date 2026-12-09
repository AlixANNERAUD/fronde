# 0015. Codex runs through codex-acp, one Codex home per account

Status: Accepted (2026-12-08)

## Context

Fronde drives coding agents on their own subscriptions over ACP
([decision 0004](0004-subscriptions-only.md)). Claude Code was the only provider. A ChatGPT
subscription gives Codex, which has an ACP adapter, `@agentclientprotocol/codex-acp`.

Codex differs from Claude Code in four ways that matter here:

- Codex keeps its ChatGPT sign-in in a file, `auth.json`, in its home (`CODEX_HOME`). It refreshes
  the sign-in itself and replaces that file to do so. There is no long-lived token to put in a
  variable.
- Codex has its own sandbox and approval prompts.
- Codex reads its global instructions, `AGENTS.md`, from its home, which all the sessions of a
  sign-in share.
- The adapter does not send Codex's usage windows over ACP.

## Decision

- A thread runs on Codex through `codex-acp`, locked with npm in `agent/package-lock.json`.
- Each Codex account has its own Codex home, `<data>/accounts/<name>/codex`. Fronde writes its
  `config.toml` at each start. On Linux, the sandbox lets only the agents of that account write
  that home. The agent can read its own account's `auth.json`. Fronde does not add a broker that refreshes
  the sign-in for the agent: that mechanism would only add security, which
  [decision 0005](0005-priorities.md) rules out.
- The session uses the mode `agent-full-access`: Codex's own sandbox is off and Codex asks for no
  approval. On Linux, Fronde's confinement wraps the process, as for Claude Code.
- At each start of an agent, Fronde deletes `AGENTS.md`, `AGENTS.override.md` and `.env` from the
  account's Codex home. Codex reads them for every thread on the account, so one thread could
  otherwise pass instructions or variables to the next.
- A Codex thread gets its instructions (the persona, `USER.md`, `MEMORY.md` and the sentence about
  the shell client) as the session's system prompt. The adapter turns it into the session's
  developer instructions, which belong to the thread. Its skills go to `.agents/skills` in the
  thread's home. The hub's MCP instructions then leave the core memory out.
- An account without a sign-in signs in by device code: Fronde runs `codex login --device-auth`
  and shows its page and code on a card of the turn. `fronde account login <name>` does the same
  in a terminal. The login runs unconfined, so it never runs in a home an agent can write: it
  runs in a fresh staging home, `<data>/accounts/<name>/login`, and its `auth.json` then replaces
  the account's by a rename. One login of an account runs at a time, in every process: a lock
  file, `<data>/accounts/<name>/login.lock`, refuses a second one. A login stops after 16
  minutes, when its code has expired.
- Fronde turns off Codex's native sub-agents and connectors in `config.toml`: sub-agents go
  through `threads_start`, as on Claude Code.
- On Linux with confinement enabled, Fronde starts a separate `codex app-server` after a
  Codex prompt returns. The process uses the account's Codex home and the thread's confinement.
  Fronde skips a read when one is in progress for the same account. This prevents two usage
  processes from refreshing the same sign-in at the same time.

## Consequences

Good: a ChatGPT subscription runs threads and sub-agents, with the same tools, memory and
confinement as Claude Code.

Good: accounts stay apart. On Linux, an agent cannot read or write another account's Codex home.
On macOS and Windows, agents run unconfined, so this separation does not apply there.

Bad: on macOS and Windows, a Codex agent runs with no sandbox at all. Codex's own sandbox is off,
and Fronde's confinement runs on Linux only.

Bad: an agent can read its own account's ChatGPT sign-in, and text that steers the agent can make
it send that sign-in out.

Good: Fronde can apply the account's usage reserve to Codex sub-agents. It initializes the app
server over standard input and output and calls `account/rateLimits/read`. The request sets
`excludeResetCreditDetails` to `true`, so the response omits reset credit details.

Bad: each read starts a short-lived process and makes a separate request. Fronde stops the
process after the response or a timeout. The read runs in the background and can finish after
the turn ends. Fronde collects no Codex usage on macOS, Windows, or with confinement disabled.

Bad: if a read is in progress for the same account, the turn skips the read and leaves the
previous reading in place until the next turn can request a new one.
