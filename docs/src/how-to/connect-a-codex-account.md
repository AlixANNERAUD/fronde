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

Or add it from the [settings page](use-the-settings-page.md#add-an-account), then restart Fronde.

A Codex account has no `oauth_token`: Fronde refuses one. With Claude accounts beside it, mark one
account of each provider `default = true` when a provider has several (see
[Configuration](../reference/configuration.md#accountsname)).

Which threads run on it:

- The threads you start from the page run on the default provider: Claude when a Claude account
  is configured, otherwise Codex.
- The main conversation keeps its provider while that provider has an account. When its provider
  has no account any more, it moves to the default provider at the next start of Fronde, without
  its account pick, model or agent session: its next message starts a new session.
- A sub-agent runs on its parent's provider. An agent starts one on Codex with `threads_start` and
  `provider = "codex"` (see [Tools](../reference/tools.md#threads)).

## 2. Sign it in

Each way below runs `codex login --device-auth` outside the agent's sandbox. It never runs in
the account's Codex home, `<data>/accounts/<name>/codex`, which the account's agents can write. It
runs in a staging home, `<data>/accounts/<name>/login`, that Fronde makes again, empty and private
(0700), for each sign-in, with only Fronde's `config.toml` in it. When the sign-in completes,
Fronde moves the new `auth.json` into the account's Codex home and removes the staging home. Your
`~/.codex` is never read or written.

The login gets `PATH`, the locale, the time zone, and the proxy and certificate variables, each
from `[agent] env`, else from Fronde's environment, as an agent gets them. It gets no other
variable, since it runs unconfined, and never the variable of an `{ env = "…" }` secret. On Windows, it runs the first of `codex.exe` and `codex.cmd`
found on the agent's `PATH`, and keeps `SystemRoot`.

ChatGPT may require device code sign-in to be turned on in the security settings of your ChatGPT
account before the page accepts a code. If the page refuses every code, look there first.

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

**From the settings page**: select *Se connecter* on the account. The page shows the button and
the code (see [Change settings in the chat](use-the-settings-page.md#sign-an-account-in)).

**From the chat**: send a message in a thread that runs on the account. Before the agent starts,
the thread shows a card, « Connecter le compte Codex « chatgpt » », with a button to the page and
the code. Once the sign-in completes, the card closes, the thread says « Compte Codex « chatgpt »
connecté. » and the agent starts on your message: there is no need to send it again. The button
« J'ai saisi le code » only closes the card; « Refuser » stops the sign-in. **Stop** stops it too.

One sign-in of an account runs at a time. Another thread on the same account shows no card: it
waits for the first sign-in, then starts signed in. **Stop** ends its wait too. A sign-in in
another process, such as `fronde account login` in a terminal while Fronde runs, is refused
instead: complete or stop the first one, then try again. Different accounts sign in at the same
time. A sign-in stops after 16 minutes, the code's 15 minutes and a margin.

When the sign-in fails, the turn ends with one of these notices:

- « Impossible de lancer la connexion … »: the `codex` command is missing, the network failed, or
  the command printed no page and code. The server's log gives the cause.
- « Code refusé ou expiré … »: the command showed a code, then the page refused it, or it
  expired.
- « Une autre connexion du compte … est en cours … »: another process signs the account in.
- « Le code du compte … a été accepté, mais Fronde n'a pas pu enregistrer la connexion … »: the
  sign-in completed, but Fronde could not move `auth.json` into the account's Codex home. The
  server's log gives the cause.
- « Connexion du compte … refusée … »: you refused the card.

Each says how to try again: send a message, or use `fronde account login`.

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
  plugins, no connectors (`apps`), no native sub-agents (`multi_agent`, `multi_agent_v2`), no
  browser or computer control (`browser_use*`, `computer_use`), no in-app features (`in_app_*`), no
  background daemon (`daemon_auto_start`), no remote plugins (`remote_plugin`), no analytics, no feedback upload, no update check, and the hub as the MCP server `fronde`, whose
  token Codex reads from `FRONDE_HUB_TOKEN`. Changes you make to the file are lost.
- At each agent start, Fronde also deletes `AGENTS.md`, `AGENTS.override.md` and `.env` from the
  account's Codex home: Codex would read them for every thread on the account, so one thread
  could pass instructions or variables to the next.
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
- **Usage readings follow turns.** The first successful read makes usage available for the
  meter and the background reserve. See [Usage and quotas](../explanation/subscriptions.md#usage-and-quotas).
- **No lasting permission.** Codex's permission options are not read yet: a card on a Codex
  thread offers no « Toujours autoriser ».
- Not yet checked on a live subscription: the device-code sign-in and its refresh, the network
  destinations under the sandbox (Fronde allows TCP 443, which `chatgpt.com` and
  `auth.openai.com` use), Codex's shell and patch tools inside Fronde's confinement, whether
  Codex loads the skills from `.agents/skills`, and whether updated memory reaches a resumed Codex
  session exactly once.
