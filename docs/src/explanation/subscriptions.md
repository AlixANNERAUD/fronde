# Why subscriptions and ACP

Fronde uses the Claude subscription you already pay for, through the same Claude Code you use in a
terminal. It does not call the Anthropic API with a key for it.

The one exception to subscriptions is an [OpenCode account](../how-to/connect-an-opencode-account.md),
which runs on the model providers you give it, with an API key or a sign-in of theirs (see
[decision 0027](decisions/0027-opencode-provider.md)). You choose it for a conversation; Claude,
Codex and Antigravity still use their subscriptions only.

## Why not an API key

- **Cost.** An assistant that reads your calendar and memory on every message is cheap on a
  subscription you already have, and adds up quickly when billed per token.
- **One account.** Your usage stays in one place, under the limits you know.
- **No key to guard.** For a subscription, the sign-in belongs to the official program: Claude
  Code receives its token as `CLAUDE_CODE_OAUTH_TOKEN`.

## Why ACP

The [Agent Client Protocol](https://agentclientprotocol.com) is how editors drive coding agents:
a JSON-RPC session over standard input and output, with streamed text, tool calls and permission
requests. Claude Code speaks it through its
[ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp), and Codex through
[its own](https://github.com/agentclientprotocol/codex-acp). Driving the agent this way means:

- Fronde runs the official client on its official sign-in, not an imitation of it.
- Fronde gets the agent's own loop: tool use, context management, web search, resumable sessions.
- The same client code drives Claude, Codex, Antigravity and OpenCode. Antigravity and OpenCode
  speak ACP directly.

The adapters and OpenCode are locked in `agent/package-lock.json` and installed with
`mise run agent`, or into the container image, so an update of one is a reviewed change.

## Other providers

What is one provider's alone is gathered in a provider profile (see
[How Fronde works](architecture.md#providers-and-models)). `[agent]` holds the settings every
provider shares, and Claude's command. Each provider also needs a sign-in design of its own. These
CLIs keep their sign-in in a home that they write during an interactive login, and Fronde never
runs a CLI in a home its agent can write: the login runs outside the agent's sandbox, so a file
that an agent planted there would act outside the sandbox too (see
[Sign Fronde in to Claude](../how-to/sign-in-to-claude.md)).

- **Codex**, through `@agentclientprotocol/codex-acp` 2.13.0 and the Codex CLI 0.172.0 it drives
  (Apache-2.0, npm packages like Claude's adapter, so its sandbox grant is its `node_modules`).
  It signs in to a ChatGPT subscription by device code, never with an API key: see
  [Connect a Codex account](../how-to/connect-a-codex-account.md). The login runs in a fresh
  staging home that no agent can write, then Fronde moves the new `auth.json` into the account's
  Codex home. Each account has its own Codex home, where Fronde writes `config.toml`: the sign-in
  kept in a file, hooks, plugins, connectors, native sub-agents, analytics and feedback off, and
  the hub as an MCP server whose token Codex reads from `FRONDE_HUB_TOKEN`, so that the token
  never travels in an ACP message. The session runs in the adapter's `agent-full-access` mode:
  Codex's own sandbox is off and it asks no approval, as Fronde's confinement wraps the process
  on Linux (see [Security model](security.md#where-the-agent-runs)). Its
  permission options are not read yet, so a card offers none of the lasting ones. The thread's
  instructions reach it as the session's system prompt, which the adapter turns into the
  session's developer instructions: Codex reads its global `AGENTS.md` from the Codex home, which
  the account's threads share. Its skills go to `.agents/skills` in the thread's home. It lists
  its models as a config option of category `model`, as Claude does.
- **Antigravity** runs through `agy acp`. The owner signs in through a Google page and pastes
  an authorization code. Each account keeps its sign-in and sessions in its own Gemini
  directory. Fronde sends the thread's instructions with the session's system prompt and
  declares the hub as an MCP server over ACP. Antigravity runs only on turns the owner starts.
  See [Connect an Antigravity account](../how-to/connect-an-antigravity-account.md).
- **OpenCode** (`opencode-ai` 1.19.6, MIT) runs through `opencode acp`. Each account lists its
  model providers: API keys, which reach it in its environment, and sign-ins that it runs itself
  (GitHub Copilot, ChatGPT, SuperGrok), in a staging directory that no agent can write. A Claude
  subscription is not offered. It lists the models of its account's providers as a config option
  of category `model`. See [Connect an OpenCode account](../how-to/connect-an-opencode-account.md).

Until a provider's permission options are read, its profile offers no lasting option and none on
a mode switch: a new provider never inherits Claude's lists.

## Usage and quotas

A subscription has two usage windows, one of 5 hours and one of a week. Fronde keeps the latest
reading for each account in `fronde.db` across restarts.

Fronde reads Claude usage from the updates the Claude adapter sends during a turn:

- A **reading only when the limits change.** Claude Code emits a `rate_limit_event` when an API
  response's rate-limit headers change (about once per percentage point); the adapter passes it
  on in `_meta["_claude/rateLimit"]` of the next `usage_update`, maybe a later turn's. A turn
  whose limits did not change brings no reading.
- **One window, documented**: its kind (`five_hour`, `seven_day`, `seven_day_opus`,
  `seven_day_sonnet`, `overage`, …), its status (`allowed`, `allowed_warning`, `rejected`), its
  reset time, and its use as a fraction from 0 to 1, each of them optional.
- **Both windows, undocumented**: Claude Code adds `unifiedWindows`, the 5-hour and weekly
  windows at once. It is marked internal and may change with any release: Fronde reads it when
  it is there and falls back on the documented window.
- **Paid extra usage in use** (`isUsingOverage`), kept as an extra window marked as a warning.
- **A turn refused for a limit**: the prompt fails with `errorKind: "rate_limit"` and the latest
  reading, whose reset time says when turns run again. The turn ends with
  « Limite d'usage atteinte, reprise vers 16:40. » (the day added when it is a day or more away)
  and the reading is kept.

What it does not send, and Fronde does not make up:

- **Nothing between turns.** Your use elsewhere (a terminal, claude.ai) shows only at Fronde's
  next turn; each window carries the time it was read.
- **No reading before Fronde's first turn**, and no plan, account or window length: the length
  comes from the kind.
- **Per-model weekly windows** only when one is the event's own window.

Every field is checked and anything odd is left out: a use outside 0 to 1 by more than a few
points (`42` would be a percentage) is dropped rather than rescaled, a value just past an edge is
clamped, a window whose reset time does not read or lies further ahead than the window lasts
(5 hours for the 5-hour window, 7 days for a weekly one, 31 days otherwise, each with 10 minutes
to spare; milliseconds, say) is refused whole, and a reading that does not parse never fails a
turn. The log names the fields it left out, never the whole `_meta`.

On Linux with agent confinement enabled, Fronde starts a separate `codex app-server` after a
Codex prompt returns. The process uses the account's Codex home and the thread's confinement
policy. Fronde requests `account/rateLimits/read` over standard input and output to read the
percentage and reset time of the 5-hour and weekly windows. The request runs in the background
and has a 5-second timeout. If a read is in progress for the account, Fronde skips the new
request. If the read fails, Fronde keeps the previous reading. Fronde collects no Codex usage
on macOS, Windows, or with agent confinement disabled.

Readings from several agent processes may arrive out of order. A window is replaced by one with a
later reset time (it started again); for the same reset time, Fronde keeps the greater use and
the worse status, so a window's use only goes down at its reset and a reading held back elsewhere
never lifts a pause. Once a window's reset time has passed, it reads as reset since the reading,
its use unknown (shown so, never as 0 %) until the next reading. Windows of kinds Fronde has no
name for are kept, four at most, and dropped when a reading of both the 5-hour and the weekly
window no longer lists them.

### One set of readings per account

Readings belong to a subscription account, the one the agent that sent them signs in with: its
thread's (see [`[accounts.<name>]`](../reference/configuration.md#accountsname)), kept under that
account's name. A reading from an agent without an account is kept nowhere.

Readings were first kept under the provider's name, then under each account's name in the same
place. Fronde moves such a reading to its account at the next start (the legacy form's account
is named `claude`, as its readings were), and `fronde check` reads it where it is until then, so
that a pause it holds is not lost at an upgrade; when the account already has a reading, the
later one is kept. A reading kept there under a name no account has is removed at start, never
given to another account: a new account's first reading comes with its next turn, the daily
counts deciding until then.

Fronde keeps a share of each window for you: past `[threads] reserve` (30 % by default) of an
account, sub-agents on that account are neither started nor sent messages, and their results wait
for your next message (see
[What background work may spend](threads.md#what-background-work-may-spend)). The line is each
account's: one account past it never stops the background work of another. The daily counts that
stand in when no reading decides are each account's too.

The reserve can pause background work even when the provider gives no reset time. A 5-hour
or weekly reading pauses the account if it reaches the reserve threshold, reports a rejection,
or warns without reporting a percentage. A paid-usage warning also pauses it. Usage limits
shows the pause on that account without predicting a reset time or claiming a charge.

The chat's usage meter and `fronde accounts` show quota readings and live counts for every
configured account. `fronde check` and the start log print one `usage:` line per account.
See [Use several conversations](../how-to/use-threads.md#see-how-much-of-your-subscription-is-used)
and [Command line](../reference/command-line.md).

## Why MCP for the tools

Fronde's tools are not wired into one agent: the hub serves them over MCP, the protocol every
agent already speaks. Fronde's own agent reaches them like any other client, at `/mcp` with the
token. The memory and calendar you use in the chat are the same ones Claude Code sees in your
terminal.

## The trade-off

A subscription is meant for a person using their own agent, and comes with usage limits. Fronde
is built for exactly that: one owner, one conversation, the owner's own machine. It is not a way
to serve other people from one subscription.

Antigravity sends no subscription quota readings over ACP. Fronde makes no separate quota request.
