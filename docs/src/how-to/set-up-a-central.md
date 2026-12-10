# Set up a central and link your machines

`fronde-central` gives each person of a household one address for their Fronde. It signs people
in, and it relays their browser to their nodes. A node is a `fronde serve` on one machine, for
one person. A node connects outbound to the central, so a laptop behind a home router opens no
port. See [ADR 0023](../explanation/decisions/0023-fronde-central.md) for the design.

The central does not run agents and does not store conversations. It stores the people, their
nodes and the pairing codes in `central.db`.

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

The central requires `secure_cookie = true` if it listens outside loopback.

Then start the central:

```sh
fronde-central serve --config central.toml
```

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

## Choose a node

A person with one node always gets that node. A person with several nodes chooses one on
*Mes machines* (`/central/`) with *Ouvrir*. The browser keeps the choice in a cookie. Reload an
open chat tab to show the newly selected node. Use *Se déconnecter* on *Mes machines* to sign out.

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
