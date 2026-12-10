# Pair two machines

Two of your nodes can work together without a central. One node accepts the link, the other node
connects to it, and you open the second node from the first one. See
[ADR 0025](../explanation/decisions/0025-node-pairing.md) for the design.

In this guide, the *desktop* accepts the link and the *laptop* connects to it. Both have
`[web]` in their configuration.

> **Warning:** the desktop can act as you on the laptop. Pair the laptop only with a desktop
> that you trust.

## 1. Make the desktop reachable

The laptop connects to the desktop, so the desktop must accept connections from it. Set one of
these:

- `[server] listen` on an address of your local network or VPN, such as `"192.168.1.10:8484"`.
  `[web] password` is then required.
- A reverse proxy that serves the desktop over https (see
  [Run behind a reverse proxy](reverse-proxy.md)).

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
fronde link http://192.168.1.10:8484 --code K7Q2-ABCD-EF12 --config fronde.toml
```

If the desktop has several addresses, give the others with `--route`, in the order of
preference. The laptop pairs through the first address that answers:

```sh
fronde link http://192.168.1.10:8484 \
  --route http://100.64.0.2:8484 \
  --route https://desktop.example.org \
  --code K7Q2-ABCD-EF12 --config fronde.toml
```

An address uses https. It can use http when its host is on this machine or in a local network
(a private, link-local or shared address, a name without a dot, or a name ending in `.local` or
`.lan`). Plain http is not encrypted: the chat, and what you type in it, are as private as that
network.

The command writes `[links.<name>]` into `fronde.toml` and stores the token. `--link-name`
chooses the name of the link, and `--name` the name that the desktop shows. Start
`fronde serve` again. The laptop connects to the desktop and stays connected.

## 4. Open the laptop from the desktop

On the computer of the desktop, open the desktop at a loopback address, such as
`http://localhost:8484`, and sign in. *Mes connexions* lists the laptop with its state and the
address that it uses. Click *Ouvrir*. The browser shows the pages of the laptop at
`http://<identifier of the laptop>.localhost:8484`, with a banner. *Revenir à ce nœud* shows the
desktop again. The laptop does not ask for its password: the desktop signed you in.

The laptop has its own browser origin, so its pages cannot use your sign-in on the desktop. A
sign-out on the desktop, or a restart of the desktop, closes the laptop pages: open it again
from *Mes connexions*.

A machine does not open from another computer, and not through a reverse proxy at another name.
The browser must resolve `<name>.localhost` to your computer, as Chromium and Firefox do.

On the laptop, *Mes connexions* lists the link, its addresses, and the one in use.

## Change the addresses

```sh
fronde route add desktop https://desktop.example.org --config fronde.toml
fronde route remove desktop http://192.168.1.10:8484 --config fronde.toml
```

`desktop` is the name of the link. Restart `fronde serve` after a change.

The laptop tries the first address first each time it connects. It returns to an earlier address
at its next connection after that address answers again. It does not close a connection that
works to try an earlier address.

## Remove a machine

On the desktop, *Retirer* closes the connection to the laptop and the pages of the laptop that
are open through the desktop, and forgets its token. The laptop logs that the desktop refused it. To end the link on the laptop too, remove its
`[links.<name>]` table. To pair again, make a new code and run `fronde link` again.

## Limits

- A machine opened through a node cannot open a third machine.
- The desktop does not use the tools of the laptop, and the laptop does not use those of the
  desktop.
- The browser extension and the notifications of the laptop do not go through the desktop.
