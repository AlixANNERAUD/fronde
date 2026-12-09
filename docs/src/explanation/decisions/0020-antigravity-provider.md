# 0020. Antigravity uses a Gemini directory per account

Status: Accepted (2026-12-08)

## Context

The Antigravity CLI speaks ACP through `agy acp`. It keeps its Google sign-in and sessions
in a Gemini directory. It takes an authorization code from standard input during sign-in.
It accepts an HTTP MCP server over ACP and sends its headers as given.

## Decision

- Pin Antigravity CLI 1.5.21 with mise and verify the installed binary's SHA-512 in
  `agent-antigravity` because the aqua package carries no checksum. The task fails until the
  owner records the SHA-512 in `agy_sha512` in `mise.toml`. Each hash covers one platform and
  architecture. Install the CLI separately from the other providers.
- Use `<data>/accounts/<name>/gemini` as the Gemini directory. Pass its absolute path with
  `--gemini-dir`. Give processes on that account access to this directory.
- Run `agy acp --login` with a private staging directory and no keyring. The staging
  directory is outside the account's sandbox write grants. Use the same account lock
  for sign-ins from chat and the terminal. Show the sign-in page on a secret card. Send
  the owner's authorization code on standard input. After a successful exit, move the
  credential file into the Gemini directory.
- Send the thread's instructions through `_meta.antigravity.systemPrompt.append`. Copy the
  shared skills to `config/skills` in the Gemini directory.
- Send the literal thread token in the ACP session's HTTP MCP declaration. Antigravity
  does not expand environment variables in the headers.
- Use Fronde's Linux sandbox. Grant ephemeral TCP bind only to Antigravity processes.
  Set `--dangerously-skip-permissions` only with that sandbox. Use a provider hook to deny
  native sub-agent, workflow and scheduling tools.
- Run Antigravity only on turns the owner starts. Carry sub-agent results into the next
  owner turn. Send no proposal review. Refuse a schedule for Antigravity, and skip a stored
  one. Keep usage readings off for this provider.

## Consequences

The account shares its sign-in, sessions and skills across its threads. The account's
processes can read the credential. The credential has the `cloud-platform` scope.

The Antigravity update server may drop old versions, so a clean install of a pinned older
version can fail once upstream stops serving it.

Antigravity listens on loopback. Landlock controls TCP bind by port and treats port zero
as a request for an ephemeral port. The grant also lets code in that process request an
ephemeral port on other interfaces.

The local probe confirmed that the CLI accepts an appended prompt and receives the
literal HTTP header. On `session/resume`, the appended system prompt keeps its first value,
so memory written later does not reach a resumed session.

The agent can write `config/hooks.json` and `antigravity-cli/settings.json` (where
`useG1Credits` is `false`) inside its Gemini directory during a session. Fronde rewrites
both files only at the next start, so they are guidance, not a boundary.

On Linux, Fronde removes `rules`, `plugins` and `agents` and writes `settings.json`,
`hooks.json` and `mcp_config.json` through directory descriptors without following symbolic
links, so only skill copying and permission tightening across the Gemini directory use paths.
A process on the same account can redirect skill copying or permission changes by
replacing a checked directory with a symbolic link.
Removal keeps one descriptor open per directory level, so the owner must delete the tree
by hand if removal runs out of descriptors.

Fronde uses descriptor-based preparation only on Linux. On other systems, an agent starts
only when `[agent] sandbox = false` is set, and it then runs without confinement, so this
code provides no boundary there. The macOS build of this code has yet to be tested.

A live subscription test is necessary to confirm `--login` exit behaviour, refresh token
rotation, whether all Google endpoints use TCP port 443, provider hook execution and
session resume after a turn.
