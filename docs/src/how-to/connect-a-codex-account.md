# Connect a Codex account

Fronde can run threads on Codex, OpenAI's coding agent, on your ChatGPT subscription. Each
`[accounts.<name>]` with `provider = "codex"` is one subscription. It signs in by device code: you
open a page, sign in to ChatGPT there and type a short code. Fronde never uses an OpenAI API key,
and never passes `OPENAI_API_KEY` or `CODEX_API_KEY` to an agent.

## Requirements

- A ChatGPT plan that includes Codex.
- The Codex adapter and CLI: `mise run agent` installs `@agentclientprotocol/codex-acp` and
  `@openai/codex` into `agent/node_modules`, beside the Claude adapter, and the container image
  ships them. Fronde finds `codex-acp` and `codex` on the agent's `PATH`: inside the checkout,
  mise puts `agent/node_modules/.bin` there; elsewhere set `[agent] env` `PATH`.

## 1. Add the account

```toml
[accounts.chatgpt]
provider = "codex"
```

A Codex account has no `oauth_token`: Fronde refuses one. With Claude accounts beside it, mark one
account of each provider `default = true` when a provider has several (see
[Configuration](../reference/configuration.md#accountsname)).

Which threads run on it:

- Without a Claude account, the main conversation and the threads you start from the page run on
  Codex.
- With a Claude account, they run on Claude, and an agent starts a sub-agent on Codex with
  `threads_start` and `provider = "codex"` (see [Tools](../reference/tools.md#threads)).

## 2. Sign it in

Either way below runs `codex login --device-auth` with the account's own Codex home,
`<data>/accounts/<name>/codex`, which Fronde makes private (0700). Your `~/.codex` is never read
or written.

**In a terminal**, as the user Fronde runs as:

```sh
fronde account login chatgpt --config fronde.toml   # the codex CLI must be on PATH
```

It prints a page and a code:

```text
Open https://auth.openai.com/codex/device and enter the code ABCD-EFGH: it expires in 15 minutes.
```

Open the page, sign in with the ChatGPT account of the subscription, type the code. The command
ends with `The Codex account chatgpt is signed in.`

**From the chat**: send a message in a thread that runs on the account. Before the agent starts,
the thread shows a card, « Connecter le compte Codex « chatgpt » », with a button to the page and
the code. Once the sign-in completes, the card closes, the thread says « Compte Codex « chatgpt »
connecté. » and the agent starts on your message: there is no need to send it again. The button
« J'ai saisi le code » only closes the card; « Refuser » stops the sign-in. **Stop** stops it too.

If the code expires or the page refuses it, the turn ends with a notice saying how to try again:
send a message for a new code, or use `fronde account login`.

## 3. Check it

- `fronde check --config fronde.toml` prints
  `account chatgpt (codex, default): signed in (<data>/accounts/chatgpt/codex/auth.json exists)`,
  or `not signed in yet` with the command to run. It checks that the file exists and never reads
  it.
- In the chat, send a message in a thread on the account: the agent answers.
- Ask the agent to call a Fronde tool, such as `memory_search`: the call shows that Codex reaches
  the hub with the thread's own token.

## What Fronde sets up

- `<data>/accounts/<name>/codex/config.toml`, written again at each agent start: the sign-in in
  `auth.json` (`cli_auth_credentials_store = "file"`, never the desktop keychain), no hooks, no
  plugins, no analytics, no feedback upload, no update check, and the hub as the MCP server
  `fronde`, whose token Codex reads from `FRONDE_HUB_TOKEN`. Changes you make to the file are
  lost.
- The agent's environment: `CODEX_HOME` (the account's Codex home), `NO_BROWSER=1` and
  `INITIAL_AGENT_MODE=agent-full-access`. No `OPENAI_*` or `CODEX_*` variable of Fronde's
  reaches it, and `[agent] env` cannot set one.
- The session runs in the adapter's `agent-full-access` mode: Codex's own sandbox is off and it
  asks no approval. Fronde's confinement wraps the process (see
  [Security model](../explanation/security.md#the-agent)). If the adapter refuses the mode, the
  agent does not start.
- The thread's persona, `USER.md` and `MEMORY.md` reach Codex as the session's system prompt, and
  the skills of `<data>/skills/` are copied to `.agents/skills` in the thread's home at each start.

## Limits

- **The agent can read its account's sign-in.** Codex refreshes `auth.json` itself, so the agent
  of every thread on the account may read and write that account's Codex home, and no other
  account's. Fronde adds no broker to hide the file (see
  [Security model](../explanation/security.md#the-agents-environment)).
- **Threads on one account share its Codex home**, their sessions included. Codex replaces
  `auth.json` atomically when it refreshes the sign-in; a refresh while several agents run on the
  same account is not verified.
- **No usage reading.** The Codex adapter does not send Codex's usage windows, so the meter
  shows nothing for a Codex account, `[threads] reserve` does not apply to it, and its background
  work is bounded by `children_per_day` and `child_turns_per_day` alone.
- **No lasting permission.** Codex's permission options are not read yet: a card on a Codex
  thread offers no « Toujours autoriser ».
- Not yet checked on a live subscription: the device-code sign-in and its refresh, the network
  destinations under the sandbox (Fronde allows TCP 443, which `chatgpt.com` and
  `auth.openai.com` use), Codex's shell and patch tools inside Fronde's confinement, and whether
  Codex loads the skills from `.agents/skills`.
