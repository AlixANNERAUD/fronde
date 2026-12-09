# Connect an Antigravity account

Use your own Google subscription with the Antigravity CLI. The credential has the
`cloud-platform` scope. The agent and the programs it runs can read the credential.
Use a Google account without access to Google Cloud resources you need to protect.

## Install the CLI

Run this command in the Fronde checkout.

```sh
mise run agent-antigravity
```

The command installs version 1.5.21. It fails until you record the binary's SHA-512
in `agy_sha512` in `mise.toml`. Check where the installed binary came from before
you compute its hash. Use the path from the error message in this command.

```sh
sha512sum /path/to/agy
```

Copy the hash into `agy_sha512` and run `mise run agent-antigravity` again. One hash
covers one platform and architecture. After verification, the task prints the path to
`agy`. Add the directory that contains the executable to Fronde's `PATH`, or set
`PATH` in `[agent] env`.
Keep `agy` in its dedicated installation directory. Fronde's sandbox grants the agent
read and execute access to that directory. If you run Fronde in a container, make the
executable available inside the container.

## Set up the account

Add the account below to your Fronde configuration. The main conversation and new
threads prefer Claude, then Codex, then Antigravity. To try Antigravity on its own, use
a separate Fronde configuration and data directory with this as the only account.
See [Configuration](../reference/configuration.md#accountsname).

```toml
[accounts.google]
provider = "agy"
```

Start Fronde and send a chat message in an Antigravity thread. Open the Google page
from the sign-in card and sign in. Paste the authorization code or the complete callback
address into the card. The turn continues after sign-in. To sign in from a terminal,
run this command and follow the prompt.

```sh
fronde account login google --config fronde.toml
```

## Check the live session

Run `fronde check --config fronde.toml` after sign-in. It reports whether the account
has a credential file. The checks below use your subscription.

1. Check that the first turn finishes. Ask it to call a Fronde tool, such as `memory_search`.
   If the first turn fails with a connection-denied error from `agy`, Fronde's Linux sandbox
   blocks `agy` from connecting to its own local listener ports. Report this failure. The
   only workaround is setting `sandbox = false` under `[agent]`, which removes filesystem
   and network confinement for every agent process on the machine.
2. While the `agy` process is still running after the first turn, read `FRONDE_HUB_TOKEN`
   from `/proc/<pid>/environ` and search `<data>/accounts/<name>/gemini` for that value.
   It must not appear in conversations or logs. If it does, stop Fronde to revoke the token,
   delete the files that contain it, and report the leak.
3. Ask it to use its question tool. Check that a form card opens and that the turn uses your answer.
4. Ask the agent to invoke an Antigravity sub-agent. Check that the provider hook denies the call.
5. Restart Fronde and send a follow-up that refers to the first turn. Check that the session resumes.

## Known limits

- On `session/resume`, Antigravity keeps the appended system prompt from the first open, so
  memory written later does not reach a resumed session.
- Live subscription behaviour is unverified for `--login` exit behaviour, refresh token
  rotation, and whether all Google endpoints use TCP port 443 alone.
