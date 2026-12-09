# Test a Codex sign-in live

The automatic tests sign Codex accounts in with a fake login program. Only the owner can check the
real device code sign-in, because it needs a ChatGPT subscription and a person who types the code
(see [decision 0014](../explanation/decisions/0014-live-tests.md)). This guide runs that check on
a development checkout, with a data directory of its own. It never reads or writes `~/.codex`.

## Requirements

- A ChatGPT plan that includes Codex. Device code sign-in may need to be turned on in the security
  settings of your ChatGPT account.
- The checkout with its tools: `mise install`, then `mise run agent` (the Codex adapter and CLI)
  and `mise run interface-build` (the chat page).

## 1. Make a test configuration

From the root of the checkout:

```sh
live=target/live-codex
mkdir -p "$live/data"
umask 077
head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n' > "$live/token"
printf fronde > "$live/password"
cat > "$live/fronde.toml" <<EOF
[server]
listen = "127.0.0.1:8485"
token = { file = "$PWD/$live/token" }

[data]
dir = "$PWD/$live/data"

[memory]
git = false

[web]
password = { file = "$PWD/$live/password" }

[accounts.live]
provider = "codex"
EOF
```

## 2. Sign in from a terminal

```sh
mise exec -- cargo run --package fronde -- account login live --config target/live-codex/fronde.toml
```

1. The command prints `Open <page> and enter the code <code>: it expires in 15 minutes.`.
2. Open the page, sign in to ChatGPT and type the code.
3. The command prints `The Codex account live is signed in.` and ends.

Check the result:

- `target/live-codex/data/accounts/live/codex/auth.json` exists, with mode 0600.
- `target/live-codex/data/accounts/live/login/` does not exist any more.
- `mise exec -- cargo run --package fronde -- check --config target/live-codex/fronde.toml`
  prints `account live (codex, default): signed in`.

## 3. Sign in from the chat

1. Delete the sign-in: `rm target/live-codex/data/accounts/live/codex/auth.json`.
2. Start the server:
   `mise exec -- cargo run --package fronde -- serve --config target/live-codex/fronde.toml`.
3. Open http://127.0.0.1:8485 and sign in with the password `fronde`.
4. Send a message. A card « Connecter le compte Codex « live » » shows a code and a button that
   opens the page.
5. Open the page, sign in to ChatGPT and type the code.
6. The card closes, the thread says « Compte Codex « live » connecté. », and the agent answers
   your message.

## 4. Optional checks

- **Two sign-ins at once.** While the card of step 3 shows its code, run the terminal command of
  step 2. It fails with `another sign-in of this account is running`.
- **Expired code.** Delete `auth.json` again, send a message and do not type the code. After 16
  minutes, the turn ends with « Code refusé ou expiré pour le compte Codex « live » ».
- **Refresh.** Leave the server running for a day and send a message. The agent answers without a
  new sign-in, and `auth.json` has a newer modification time.

## 5. Record and clean up

Write what you saw in the list of unchecked behaviour at the end of
[Connect a Codex account](connect-a-codex-account.md): remove each item that the test confirmed.

Stop the server, then delete the test directory with its sign-in:
`rm -rf target/live-codex`. To end the session on the OpenAI side too, sign out of the device in
the security settings of your ChatGPT account.
