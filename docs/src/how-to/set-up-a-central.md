# Set up a central and link your machines

`fronde-central` gives each person of a household one address for their Fronde. It signs people
in, and it relays their browser to their nodes. A node is a `fronde serve` on one machine, for
one person. A node connects outbound to the central, so a laptop behind a home router opens no
port. See [ADR 0023](../explanation/decisions/0023-fronde-central.md) for the design.

The central does not run agents and does not store conversations. It stores the people, their
nodes and the pairing codes in `central.db`.

## Use Docker Compose

This is an alternative to installing the binary. From the checkout on the Linux host
(Docker Engine 28 or later, Compose with `up --wait`), copy the configuration **once**:

```sh
sudo install -D -m 0644 deploy/central/central.example.toml /etc/fronde/central.toml
docker compose -f deploy/central/compose.yaml up --build --detach --wait
```

This builds the [central image](../reference/container-image.md#central) only. It publishes
`127.0.0.1:8485` on the host. Keep `listen = "0.0.0.0:8485"` **inside** the container and
`secure_cookie = true`. Put [HTTPS in front](#2-serve-it-over-https) before signing in. The
default shares one origin. For several nodes, [give each its own origin](#give-each-node-its-own-origin)
first. To use a different file, export its absolute path as `FRONDE_CENTRAL_CONFIG` before
starting Compose. After editing the host file, recreate the container so it mounts the
new file:

```sh
docker compose -f deploy/central/compose.yaml up --force-recreate --detach --wait
```

Create a person in a private terminal. Replace `owner` with a name of your choice. The
command prints their initial password once:

```sh
docker compose -f deploy/central/compose.yaml exec central \
  /app/fronde-central person add owner --config /config/central.toml
```

[Back up](../reference/data-directory.md#back-up-and-restore-fronde) `central.toml` and the
`central-data` volume with the central stopped. The volume holds `central.db`, not a node's
files. Never share a data volume between services or run `down --volumes` to upgrade.

## 1. Configure the central

To build the binary from the repository, run `mise exec -- cargo build --release -p fronde-central`.
The binary is at `target/release/fronde-central`.

On the server, write `central.toml`:

```toml
[server]
# A reverse proxy in front of the central serves https.
listen = "127.0.0.1:8485"
# The central is served over https: the cookies are Secure.
secure_cookie = true
# Optional: an origin for each node, https://<node id>.fronde.example.org.
# node_domain = "fronde.example.org"

[data]
dir = "/var/lib/fronde-central"
```

See [Central](../reference/central.md) for every setting.

## 2. Serve it over https

Put a reverse proxy in front of the central, as for a node (see
[Run behind a reverse proxy](reverse-proxy.md)). The proxy must:

- send the `Host` header unchanged;
- pass WebSocket upgrades through, on every path: the chat uses `/ws`, and the nodes use
  `/node/ws`;
- keep these connections open for a long time. The central and the nodes send a ping every 20
  seconds, so a proxy that closes a connection after 60 idle seconds is enough.

With Caddy:

```text
fronde.example.org {
    reverse_proxy 127.0.0.1:8485
}
```

The central requires `secure_cookie = true` if it listens outside loopback. Use a certificate
for the central's hostname from a publicly trusted authority. The node's persistent connection
uses built-in public trust roots, even if a private certificate worked for pairing.

For a native install, start the central:

```sh
fronde-central serve --config central.toml
```

## Give each node its own origin

By default, all the nodes of a person share the address of the central. A page of one node can
then act as the person on the central and on their other nodes. Also, the chat does not install
as an app. With `node_domain`, each node has the address `https://<node id>.<node_domain>`, and
the browser keeps them apart. Use it when you run several nodes. See
[ADR 0023](../explanation/decisions/0023-fronde-central.md).

You need:

- a domain whose DNS you control;
- a wildcard DNS record;
- a wildcard certificate. A public authority gives it only after a DNS-01 challenge, so the proxy
  needs an API token of your DNS provider.

1. Create two DNS records that name the server:

   ```text
   fronde.example.org.    A    203.0.113.10
   *.fronde.example.org.  A    203.0.113.10
   ```

2. Add the DNS module of your provider to Caddy. For Cloudflare:

   ```sh
   caddy add-package github.com/caddy-dns/cloudflare
   ```

3. Serve both names. The proxy must send the `Host` header unchanged, as Caddy does:

   ```text
   fronde.example.org, *.fronde.example.org {
       tls {
           dns cloudflare {env.CLOUDFLARE_API_TOKEN}
       }
       reverse_proxy 127.0.0.1:8485
   }
   ```

   Give Caddy the variable `CLOUDFLARE_API_TOKEN`, a token that can edit the DNS records of that
   zone only.

4. Set the host name of the central in `central.toml`, then restart the central. For Docker,
   keep the container's existing `listen` value instead of the native one shown here:

   ```toml
   [server]
   listen = "127.0.0.1:8485"
   secure_cookie = true
   node_domain = "fronde.example.org"
   ```

What changes:

- Each person signs in again. The sign-in cookie has a new name.
- *Ouvrir* goes to the node's own address. Bookmarks and apps are for one node.
- The central serves `fronde.example.org` and the addresses of the nodes only. It refuses every
  other host name and address. So the routes of each link must use `https://fronde.example.org`.
  Change a link with `fronde route add` and `fronde route remove`.
- Update the nodes. The interface of an older node can show its own sign-in form when the session
  ends.
- *Se déconnecter* also closes the nodes in the person's other browsers.

To put each node on a phone's home screen, open the node from *Mes machines*, then use the
browser's *Add to Home Screen*.

## 3. Add the people

On the server, add each person. The command shows a random password once:

```sh
fronde-central person add maman --config central.toml
```

A name has 1 to 32 characters: lowercase letters a-z, digits or `-`, and it starts with a
letter. Give the password to the person. They can change it on the central's page, under
*Mot de passe*.

If a person forgets their password, give them a new one:

```sh
fronde-central person password maman --config central.toml
```

## 4. Link a machine

1. The person signs in at `https://fronde.example.org`. Without a machine, the central shows
   their page, *Mes machines*.
2. They click *Ajouter une machine*. The central shows a code such as `K7Q2-ABCD-EF12`. The
   code is valid for 10 minutes and works once.
3. On the machine, they stop any running `fronde serve`. They run the following command
   with a configuration that has `[web]`.

   ```sh
   fronde link https://fronde.example.org --code K7Q2-ABCD-EF12 --config fronde.toml
   ```

   The command stores the node token as a stored secret, and writes `[links.<name>]` into
   `fronde.toml`. `--name laptop` sets the name that the central shows. The default is the
   machine's host name. Give other addresses of the central with `--route` (see
   [Configuration](../reference/configuration.md#linksname)). A node linked by an earlier
   version keeps its `[central]` table.
4. They start `fronde serve`. The node connects to the central and stays connected. If the
   connection fails, the node tries again after 1 second, then after longer waits, up to 30
   seconds.

The person opens `https://fronde.example.org` and gets the chat of their node. The central
signed them in, so the node does not ask for its own password.

### Link a Compose node

For the [Compose node](run-in-docker.md#docker-compose), use these commands on the **node**
host instead of steps 3 and 4. Replace the HTTPS address and name. In *Mes machines*, select
*Ajouter une machine* and enter the one-time code at the terminal prompt. The one-off
container can update the configuration in `/edit`. The running node still mounts it read-only.

```sh
docker compose -f deploy/node/compose.yaml stop node
docker compose -f deploy/node/compose.yaml run --rm --no-deps \
  --volume "${FRONDE_NODE_DIR:-/etc/fronde/node}/config:/edit" \
  --entrypoint /bin/bash node -ec '
    read -rs -p "One-time code: " code
    echo
    exec /app/fronde link https://fronde.example.org --name server \
      --code "$code" --config /edit/fronde.toml'
docker compose -f deploy/node/compose.yaml up --detach --wait
```

To check the link, refresh *Mes machines* at `https://fronde.example.org/central/`.
Look for *en ligne* next to the node, then select *Ouvrir* and check that its chat loads.
Pairing and container health alone do not confirm a live connection. If the node stays
offline, check the [HTTPS setup](#2-serve-it-over-https) and the node's logs with
`docker compose -f deploy/node/compose.yaml logs --tail 50 node`.

## Choose a node

With `node_domain`, a person opens each node from *Mes machines* with *Ouvrir*, and each tab keeps
its node. The rest of this section is for a central without it.

To choose a node, go to *Mes machines* (`/central/`) and click *Ouvrir*. The browser remembers
the choice in a cookie. Reload an open chat tab to show the newly selected node. Use
*Se déconnecter* on *Mes machines* to sign out.

If you have one node and the browser has no saved choice, the central opens that node
automatically. If the browser remembers a node you removed or one from a previous account,
the central takes you back to *Mes machines* instead. Click *Ouvrir* even if only one node
remains. The central does not forward the earlier request to that node.

When the chosen node is not connected, the central answers at once with the page
*... est hors ligne*. It keeps no message for later.

## Remove a node

On *Mes machines*, *Retirer* removes the node. The central closes its connection, closes the
chats that are open in browsers, and forgets its token. The node logs that the central refused it and stops trying. To link it again, make a new
code and run `fronde link` again.

## Without a central

Two nodes of the same owner can also work together directly. See
[Pair two machines](pair-two-machines.md).

## Limits

- The central serves plain HTTP. Use a reverse proxy for https.
- The central sees the traffic that it relays, in memory. It does not write it.
- The central does not start the nodes of the people yet. Start each node yourself, on the
  server or on the person's machine.
- Notifications from a node and the browser extension do not go through the central yet.
