# Connect an OpenCode account

Fronde can run threads on [OpenCode](https://opencode.ai), an open-source coding agent. OpenCode
runs on the model providers that you connect to it: an API key, or a sign-in that OpenCode runs
itself, such as GitHub Copilot.

A Claude Pro or Max subscription goes through a Claude account, not through OpenCode (see
[Sign Fronde in to Claude](sign-in-to-claude.md)). Fronde offers no Claude sign-in through
OpenCode, and refuses a `claude setup-token` token as an API key. An Anthropic API key works.

## Requirements

- `opencode`: `mise run agent` installs `opencode-ai` 1.19.6 into `agent/node_modules`, beside the
  Claude and Codex adapters, and the container image ships it. Fronde finds `opencode` on the
  agent's `PATH`: inside the checkout, mise puts `agent/node_modules/.bin` there; elsewhere set
  `[agent] env` `PATH`.
- A model provider account: an API key, or a subscription that one of the sign-ins below opens.

## 1. Add the account

An account connects one or more model providers, each under the id that OpenCode gives it.

```toml
[accounts.opencode]
provider = "opencode"
sign_in = ["github-copilot"]
model = "openrouter/anthropic/claude-sonnet-4.5"   # optional, see "Choose the default model"

[accounts.opencode.api_keys]
openrouter = { stored = "opencode_openrouter" }
anthropic = { env = "FRONDE_ANTHROPIC_KEY" }
```

Or add the account from the [settings page](use-the-settings-page.md#add-an-account) and connect
each model provider there, then restart Fronde.

`sign_in` accepts these ids:

| Id | Subscription | What you do |
| --- | --- | --- |
| `github-copilot` | GitHub Copilot | Open `github.com/login/device` and type the code. |
| `openai` | ChatGPT Plus or Pro, through OpenCode | Open OpenAI's page and type the code. |
| `xai` | SuperGrok | Open xAI's page and type the code. |

`api_keys` accepts any model provider id that OpenCode lists and that signs in with one key.
Fronde gives the key to OpenCode in the variable that OpenCode names for the provider:

| Id | Variable |
| --- | --- |
| `anthropic` | `ANTHROPIC_API_KEY` |
| `openai` | `OPENAI_API_KEY` |
| `openrouter` | `OPENROUTER_API_KEY` |
| `google` | `GOOGLE_GENERATIVE_AI_API_KEY` |
| `mistral` | `MISTRAL_API_KEY` |
| `groq` | `GROQ_API_KEY` |
| `deepseek` | `DEEPSEEK_API_KEY` |
| `xai` | `XAI_API_KEY` |

For another id, Fronde uses the common variable of the provider if it knows it, else
`FRONDE_OPENCODE_KEY_<ID>`. In all cases, OpenCode's configuration names the variable, so the key
reaches the provider.

An API key is a secret reference: `{ stored = "…" }`, `{ file = "…" }` or `{ env = "…" }`. Each
account connects a model provider one way: with `sign_in` or with `api_keys`.

These do not work:

- Sign-ins that need a browser on the machine that runs Fronde: GitLab, Poe, DigitalOcean,
  Snowflake, and the browser form of the ChatGPT sign-in.
- Providers that need cloud credentials instead of one key, such as Amazon Bedrock, Google Vertex
  and Azure.
- Model servers on your own network, such as Ollama: the agent's sandbox lets it connect to port
  443, port 53 and Fronde only.

## 2. Give an API key

**From the settings page**: on the account, select *Ajouter un fournisseur de modèles*, select the
provider, paste the key and select *Enregistrer*. Fronde stores the key sealed and adds it to
`api_keys`. *Changer la clé* replaces it. Restart Fronde after you add a model provider.

**In a terminal**: store the key that your configuration names, with the key on standard input:

```sh
fronde secret set opencode_openrouter --origin https://opencode.ai --config fronde.toml
```

## 3. Sign in

Each way below runs `opencode auth login` outside the agent's sandbox, in a staging directory
that no agent can write. When the sign-in completes, Fronde adds the new sign-in to the account's
`auth.json`.

**In a terminal**, as the user that runs Fronde:

```sh
fronde account login opencode --config fronde.toml
```

The command runs OpenCode's login for each `sign_in` id that has no sign-in yet, or for each one
when all have one. Answer OpenCode's questions in the terminal. This is the only way to sign in to
GitHub Copilot on GitHub Enterprise.

**From the settings page**: select *Se connecter* beside the model provider. The page shows the
button and the code.

**From the chat**: send a message in a thread on the account. Before the agent starts, the thread
shows a card with a button to the provider's page and the code. With more than one missing
sign-in, each start of an agent asks for the next one. For GitHub Copilot, the card and the
settings page sign in to GitHub.com.

## 4. Check it

- `fronde check --config fronde.toml` prints one line for the account, with each model provider,
  such as `account opencode (opencode, default): openrouter: stored secret opencode_openrouter
  opens; github-copilot: signed in`. It never prints a key.
- In the chat, select *OpenCode* for a new conversation and send a message.
- Ask the agent to call a Fronde tool, such as `memory_search`.

## Choose the default model

A thread that names no model runs on the account's `model`: sub-agents started without one,
scheduled tasks and *Modèle par défaut*. Without `model`, OpenCode picks one itself, which may not
be the one you want: with only an OpenRouter key, 1.19.6 picked an image model.

Write it as OpenCode names it, `provider/model`, with a provider that the account connects:
`openrouter/anthropic/claude-sonnet-4.5`. Set it in `fronde.toml`, or on the settings page in
*Modèle par défaut* of the account, then restart Fronde. An empty field removes it.

The model of a conversation wins over the account's. A model that OpenCode does not offer fails
the turn with a notice that names it. `fronde check` prints the account's model, and does not
check that OpenCode offers it.

The model list of a new conversation shows the models of the default OpenCode account. It fills
after the first agent of that account starts.

## What Fronde sets up

- `<data>/accounts/<name>/opencode/data/`: OpenCode's data directory, with `auth.json` and the
  session database. The agents of the account may write it.
- `<data>/accounts/<name>/opencode/threads/<thread>/`: OpenCode's configuration, cache and state,
  one per thread. Fronde empties the configuration at each agent start.
- `OPENCODE_CONFIG_CONTENT`, which wins over configuration files: only the account's model
  providers are on, the hub is the MCP server `fronde`, the thread's instructions are read from
  its home, native sub-agents (`task`) are denied, and sharing, updates, snapshots, language
  servers and formatters are off. It holds no key and no token: it names variables.
- No configuration file of the working directory, no outside plugin, no file of Claude Code
  (`OPENCODE_DISABLE_PROJECT_CONFIG`, `OPENCODE_PURE`, `OPENCODE_DISABLE_CLAUDE_CODE`).
- The session runs in OpenCode's `build` mode. A permission card offers *allow once* and *reject*.
- OpenCode serves its own HTTP API on a loopback port. Fronde gives it a new password at each
  start, and on Linux the sandbox lets it listen on one port only.

## Limits

- **No usage reading.** Fronde shows no usage for OpenCode. `[threads] reserve` cannot hold its
  background work: the daily limits `children_per_day` and `child_turns_per_day` apply. With an
  API key, each turn costs money.
- **The agent can read its account's keys and sign-ins.** Keys are in its environment, and
  sign-ins are in a directory that it may write (see
  [Security model](../explanation/security.md#the-agents-environment)).
- **Threads on one account share its data directory**, their sessions included. A thread can
  change what the other threads of the account read from it.
- **Not verified with a real account:** each sign-in end to end, a turn on a real model provider,
  and token refresh while several agents run on one account.
