# Pair two machines

Two of your nodes can work together without a central. One node accepts the link, the other node
connects to it, and you open the second node from the first one. See
[ADR 0025](../explanation/decisions/0025-node-pairing.md) for the design.

In this guide, the *desktop* accepts the link and the *laptop* connects to it. Both have
`[web]` in their configuration.

> **Warning:** the desktop can act as you on the laptop. Pair the laptop only with a desktop
> that you trust.

## 1. Serve the desktop over https

The laptop connects to the desktop over https. Put a reverse proxy with a certificate in front of
the desktop (see [Run behind a reverse proxy](reverse-proxy.md)). The certificate must come from
a public authority. A VPN service that serves a local port over https with such a certificate
also works. Keep `[server] listen` on a loopback address, and set `[web] password`.

Leave `[web] secure_cookie` off. With it, the desktop refuses a sign-in at `http://localhost`,
which is where you open the laptop (step 4).

## 2. Make a pairing code

On the desktop, sign in, open *Mes connexions* and click *Ajouter une machine*. The page shows a
code such as `K7Q2-ABCD-EF12`. The code is valid for 10 minutes and works once.

Without a browser, run this command on the desktop. `fronde serve` can run meanwhile:

```sh
fronde pair code --config fronde.toml
```

## 3. Link the laptop

On the laptop, stop `fronde serve`, then run:

```sh
fronde link https://desktop.example.org --code K7Q2-ABCD-EF12 --config fronde.toml
```

If the desktop has several addresses, give the others with `--route`, in the order of
preference. The laptop pairs through the first address that answers:

```sh
fronde link https://desktop.local.example.org \
  --route https://desktop.vpn.example.org \
  --route https://desktop.example.org \
  --code K7Q2-ABCD-EF12 --config fronde.toml
```

An address uses https. Plain http works only for this machine (`localhost`, `127.0.0.1` or
`::1`), such as the local end of an SSH tunnel.

The command writes `[links.<name>]` into `fronde.toml` and stores the token. `--link-name`
chooses the name of the link, and `--name` the name that the desktop shows. Start
`fronde serve` again. The laptop connects to the desktop and stays connected.

## 4. Open the laptop from the desktop

On the computer of the desktop, open the desktop at a loopback address, such as
`http://localhost:8484`, and sign in. *Mes connexions* lists the laptop with its state and the
address that it uses. Click *Ouvrir*. The browser shows the pages of the laptop at
`http://<identifier of the laptop>.localhost:8484`, with a banner. *Revenir à ce nœud* shows the
desktop again. The laptop does not ask for its password: the desktop signed you in. The desktop
must have a web password configured to open a machine. With `[web] auth = "none"`, its own chat
still works, but it does not open a paired machine.

To [start a separate conversation](use-threads.md#start-a-thread), press the plus button in a
chat and choose the connected laptop. You can also choose *Nouvelle conversation* beside the
laptop in *Mes connexions*. Check the laptop's name in the banner before adding files. The laptop
receives the files as soon as you add them and creates the thread on the first send. This does
not move an existing thread, a draft or files from the desktop. If the laptop disconnects,
reconnect it and choose it again. Fronde does not send the message to another machine.

If you see only *Ouvrir*, the laptop has not advertised support for starting a conversation.
You can still open it normally. To enable the shortcut, update both the laptop's node and its web
interface and restart the node. In [simple mode](use-simple-mode.md), the laptop has only one
conversation. Fronde asks you to open that conversation instead of starting another.

The laptop has its own browser origin, so its pages cannot use your sign-in on the desktop. A
sign-out, a new password or a restart of the desktop closes the laptop pages: open the laptop
again from *Mes connexions*.

A machine does not open from another computer, and not through a reverse proxy at another name.
The browser must resolve `<name>.localhost` to your computer, as Chromium and Firefox do.

On the laptop, *Mes connexions* lists the link, its addresses, and the one in use.

## Change the addresses

```sh
fronde route add desktop https://desktop.example.org --config fronde.toml
fronde route remove desktop https://desktop.local.example.org --config fronde.toml
```

`desktop` is the name of the link. Restart `fronde serve` after a change.

The laptop tries the first address first each time it connects. It returns to an earlier address
at its next connection after that address answers again. It does not close a connection that
works to try an earlier address. An address that refuses the token of the laptop is not tried
again until the laptop restarts.

## Remove a machine

On the desktop, *Retirer* closes the connection to the laptop and the pages of the laptop that
are open through the desktop, and forgets its token. The laptop logs that the desktop refused it. To end the link on the laptop too, remove its
`[links.<name>]` table. To pair again, make a new code and run `fronde link` again.

## Limits

- A machine opened through a node cannot open a third machine.
- The desktop does not use the tools of the laptop, and the laptop does not use those of the
  desktop.
- The browser extension and the notifications of the laptop do not go through the desktop.
