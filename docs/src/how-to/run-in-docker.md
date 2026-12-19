# Run in Docker

A headless node runs agents for one person. It serves the web interface without starting a
desktop or a browser. It works alone or [links to a central](set-up-a-central.md). See
[Container image](../reference/container-image.md) for what is inside.

## Docker Compose

Use a Linux host with [Landlock](#the-agents-sandbox), Docker Engine 28 or later with its
default user mapping, Compose with `up --wait` and OpenSSL. Older Docker versions can
[expose loopback ports to the LAN](https://docs.docker.com/engine/network/port-publishing/).
Run from the checkout on the Docker host:

```sh
sudo sh deploy/node/init.sh
docker compose -f deploy/node/compose.yaml up --build --detach --wait
curl -fsS http://127.0.0.1:8484/health   # ok
```

The first command runs **once**. It refuses to overwrite `/etc/fronde/node`. It copies
`deploy/node/fronde.example.toml` to `config/fronde.toml` there and creates a random MCP token
and a separate web password in `secrets/`. Leave `listen = "0.0.0.0:8484"` inside the container.
Compose publishes only `127.0.0.1:8484` on the host. The HTTP health check does not test
sign-in or an agent. With this default port, run `python3 .github/scripts/check_sign_in.py node`
from the checkout on the Docker host to check the sign-in page and its JavaScript and CSS
without signing in. This checks what the node serves, not whether a browser can run the page,
reach it through a proxy or sign in to a provider.

Keep `secure_cookie = true`. Choose where the browser signs in:

- **On the node:** put an [HTTPS reverse proxy](reverse-proxy.md) on the same host and
  open its HTTPS address. Read the password in a private terminal with
  `sudo cat /etc/fronde/node/secrets/fronde_password`. Keep it out of logs.
- **On a central:** [set up the central](set-up-a-central.md#use-docker-compose) over HTTPS
  and [link this node](set-up-a-central.md#link-a-compose-node). For access through the
  central alone, the node needs no incoming proxy or public port. Use the central's login.

In [My connections](use-the-settings-page.md#sign-an-account-in), sign in to the preconfigured
[Codex account](connect-a-codex-account.md).

- The running node can read but not change the configuration or web password. To add or remove
  accounts, change `[data]` or select a different provider, edit the host's configuration.
  Keep the files private (uid 65532, mode 0600). Apply changes with
  `docker compose -f deploy/node/compose.yaml up --force-recreate --detach --wait`.
- [Back up](../reference/data-directory.md#back-up-and-restore-fronde) the `node-data` volume
  with the node stopped. It holds `fronde.db`, attachments, agent homes and provider sign-ins.
  Back up `/etc/fronde/node/keys/master.key` [separately](#stored-secrets) when Fronde creates
  it and after each rotation. Keep the configuration and access files too. Do not use
  `down --volumes` to update the node.
- To use a different host directory, export `FRONDE_NODE_DIR` as an absolute path **outside**
  the checkout, pass it to `sudo sh deploy/node/init.sh "$FRONDE_NODE_DIR"` on first install
  and keep it set for Compose.

## Without Compose

### 1. Build the image

From a checkout:

```sh
docker build -t fronde .
```

The build installs the toolchain pinned in `mise.toml` and runs `mise run build`, as CI does.

### 2. Prepare the configuration and the secrets

In the container, Fronde must listen on every interface and keep its data on the volume:

```toml
[server]
listen = "0.0.0.0:8484"
token = { file = "/run/secrets/fronde_token" }

[data]
dir = "/data"
timezone = "Europe/Paris"
user = "alex"

[web]
password = { file = "/run/secrets/fronde_password" }
```

Create the secrets. Fronde runs as uid 65532, which must be able to read them:

```sh
(set -C; umask 077 && openssl rand -hex 32 > fronde_token)
(set -C; umask 077 && openssl rand -hex 24 > fronde_password)
sudo chown 65532:65532 fronde_token fronde_password
```

Read `fronde_password` in a private terminal. Use bind mounts to preserve uid 65532 and mode
0600. Fronde refuses shared secret files, such as a secret mounted as root with mode 0444.

### 3. Run it

```sh
docker run -d --name fronde -p 127.0.0.1:8484:8484 --ulimit core=0 \
  -v ./fronde.toml:/config/fronde.toml:ro \
  -v ./fronde_token:/run/secrets/fronde_token:ro \
  -v ./fronde_password:/run/secrets/fronde_password:ro \
  -v fronde-data:/data \
  -e CLAUDE_CODE_OAUTH_TOKEN \
  fronde
```

`-e CLAUDE_CODE_OAUTH_TOKEN` passes the variable from your shell without writing it on the command
line. `--ulimit core=0` keeps a crash from writing a core dump with secrets in it; Fronde also
turns core dumps off for itself at start. [Sign Fronde in to Claude](sign-in-to-claude.md) says how to get it.

The `fronde-data` volume keeps the memory, the conversation and the agent's home, where Claude
keeps its settings. [Back up the volume](../reference/data-directory.md#make-the-backup)
with the node stopped. Keep the master key for [stored secrets](#stored-secrets) separate.

### 4. Check it

```sh
docker ps          # STATUS shows (healthy) once /health answers
docker logs fronde
```

Then open <http://127.0.0.1:8484>. To reach it from other devices, put it
[behind a reverse proxy](reverse-proxy.md) with https.

## The agent's sandbox

Fronde confines its agent with Landlock and a seccomp filter of its own (see
[Where the agent runs](../explanation/security.md#where-the-agent-runs)), which the host's kernel
provides: a container cannot bring its own. Docker's default seccomp profile allows both. Check
that the host enables Landlock:

```sh
cat /sys/kernel/security/lsm   # the list must include landlock
```

Debian 12 and later, Ubuntu 22.04 and later, Fedora and Arch enable it. Fronde also needs Linux
6.2 or later (Landlock ABI 3), which Debian 12's own kernel (6.1) is not: on such a host, install
a newer kernel (`bookworm-backports` has one). Ubuntu 22.04
needs its HWE kernel for the same reason. `docker logs fronde` shows an `agent sandbox:` line at
start that says what the kernel enforces. Without it, the agent does not start. In the
container, the agent's home is `/data/home` and no host socket (D-Bus, the user manager, the
Docker socket) is there unless you mount it: do not mount one.

## Limits

A container has no systemd user manager, so [`[agent.limits]`](../reference/configuration.md#agentlimits)
does not apply there: `docker logs fronde` shows `agent limits: none (no systemd-run here)`.
Cap the container instead, which holds Fronde and its agent:

```sh
docker run … --memory 3g --cpus 2 --pids-limit 1024 …
```

(`mem_limit`, `cpus` and `pids_limit` in Compose). Each thread has its own agent, and at most
[`[threads] max_running`](../reference/configuration.md#threads) of them run at once (3 by
default; one idle for `idle_stop`, 10 minutes, stops): without systemd, that number and the
container's `--memory` are the agents' whole budget, and `[agent.limits] total_memory` does not
apply. Count about 0.5 GiB for each agent with its Claude Code, plus Fronde itself, when you
pick `--memory`; lower `max_running` on a small machine. When the container runs out of memory, the
kernel kills the agent first: Fronde starts it with the highest `oom_score_adj` (1000), and
the chat starts a new one at the next message. Fronde sets no `ulimit` of its own besides core
dumps (none for the agent): Linux counts processes per user, not per container, and the
agent's Node.js reserves far more address space than it uses, so neither `RLIMIT_NPROC` nor
`RLIMIT_AS` caps it well; `--pids-limit` and `--memory` do.

## Stored secrets

[`fronde secret`](store-a-secret.md) needs a master key outside the data volume, so that a
backup does not hold the key with the secrets it opens. The default location beside the
configuration is read-only here. Compose already mounts a separate key directory.

With `docker run`, give the key a directory writable by uid 65532:

```sh
mkdir -m 700 fronde-keys && sudo chown 65532 fronde-keys
```

name the file in the configuration:

```toml
[secrets]
backend = "file"
master_key = { file = "/keys/master.key" }
```

(`backend = "file"` says what `auto` would find anyway in a container, which has no keychain and
no systemd credential.)

and add `-v ./fronde-keys:/keys` to `docker run`.

Do not mount the configuration's directory writable instead: the agent runs as the
same user and could then change the configuration, component hashes included. Then store a
secret through the running container, the value on standard input:

```sh
docker exec -i fronde /app/fronde secret set caldav --origin https://cloud.example \
  --config /config/fronde.toml < caldav-password
```

With Compose, replace `docker exec -i fronde` by
`docker compose -f deploy/node/compose.yaml exec -T node`. The first secret creates
`/keys/master.key` in the container. Back it up then and after each
[rotation](store-a-secret.md#rotate-the-master-key). Keep the keys in protected storage
separate from the volume backups. Record which key opens each snapshot and keep the older
keys for as long as you keep the snapshots that need them.
