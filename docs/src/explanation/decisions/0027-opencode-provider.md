# 0027. OpenCode runs on the model providers you connect

Status: Accepted (2026-12-10)

## Context

[Decision 0004](0004-subscriptions-only.md) says that agents run on subscriptions only, and that
Fronde never uses an API key. The owner also wants to run threads on model providers that no
subscription of the other agents covers: API keys (Anthropic, OpenAI, OpenRouter, Google, Mistral
and others), GitHub Copilot, and the other sign-ins of OpenCode.

OpenCode is an open-source coding agent that speaks ACP with `opencode acp`. It differs from the
other agents in these ways:

- One installation runs on many model providers. It reads their keys from environment variables
  that its configuration can name.
- It runs the sign-ins itself and keeps them in `auth.json` in its data directory.
- It reads configuration, plugins, programs and instructions from several directories, and runs
  programs from its cache.
- `opencode acp` serves an HTTP API on a loopback TCP port and talks to itself through it.

## Decision

- Fronde adds the provider `opencode`. The OpenCode program is locked with the adapters in
  `agent/package-lock.json`.
- An account lists its model providers: `api_keys` (secret references) and `sign_in`
  (`github-copilot`, `openai`, `xai`: the sign-ins that need no browser on the node). One account
  holds several, since the chat has no account choice: the model choice then covers them.
- An account may name a `model`, as `provider/model`, for its threads that name none. Fronde
  chooses it through the session's model option at each start, as for a thread's own model, so
  that a model OpenCode does not offer fails the turn instead of being replaced.
- A Claude subscription stays on the Claude provider. Fronde offers no Claude sign-in through
  OpenCode and refuses a `claude setup-token` token as a key. This amends decision 0004 for
  OpenCode accounts only.
- Fronde gives OpenCode all its settings in `OPENCODE_CONFIG_CONTENT`, turns off the
  configuration of the working directory and outside plugins, and enables only the account's
  model providers.
- Each account has a data directory that its agents share, for the sign-ins and the sessions. The
  configuration, cache and state are one directory per thread, because OpenCode runs programs
  from its cache.
- A sign-in runs in a staging directory that no agent can write. Fronde adds its entry to the
  account's `auth.json`.
- On Linux, Fronde picks a free port for OpenCode's server, lets the agent listen on that port
  only, and sets a new password at each start.
- For OpenCode, a permission card is a way for the owner to follow and steer the agent, not a
  control against it: the agent knows the password of its own server and can answer the cards
  through that loopback API. Landlock and seccomp are the boundary, on Linux only.
- OpenCode gives no usage reading: Fronde shows none, and the daily limits bound its background
  work.

## Consequences

Good: threads run on any model provider that OpenCode supports with a key or a device sign-in.

Good: keys stay sealed in `fronde.db` and reach OpenCode in its environment only.

Bad: with an API key, each turn costs money, and no usage reserve holds background work.

Bad: an agent can read its account's keys and sign-ins, and can drive its own OpenCode through its
local server. Fronde's sandbox still bounds what it reaches.
