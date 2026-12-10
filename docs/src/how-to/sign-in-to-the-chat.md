# Sign in to the chat

One Fronde serves one person: you. This guide covers signing in to the chat page, signing out of
every browser, and turning signing in off on your own machine.

## Sign in

Open Fronde's address. The sign-in page (*Connexion*) asks for *Mot de passe*: the password of
[`[web] password`](../reference/configuration.md#web).

A wrong password is answered after a second, with *Mot de passe incorrect.* Fronde checks one
attempt at a time: during that second, another attempt gets *Trop d'essais, réessaie dans une
seconde.*

The browser stays signed in until 30 days pass without a visit.

## Sign out

*Se déconnecter*, in the chat's header, signs the browser out.

To sign every other browser out, change the password on the
[settings page](use-the-settings-page.md#password). To sign every browser out, write a new
password to the password file and restart. Changing `server.token` does the same.

## Use the chat without a password

On a machine that only you use, you can turn signing in off:

```toml
[server]
listen = "127.0.0.1:8484"

[web]
auth = "none"
```

Fronde accepts it only while `listen` is a loopback address, and then answers only requests for
`localhost` or a loopback address. Open the chat at `http://127.0.0.1:<port>` or
`http://localhost:<port>`, with the port of `listen`. The chat then has no *Se déconnecter*.

Every user and every process of this machine can then use the chat and answer its cards,
permission cards included. Do not use it on a shared machine, or behind a reverse proxy or a port
forward.

## Install the chat on a phone

Use the browser to add the chat to the home screen. The browser requires HTTPS or a
loopback address such as `localhost`, `127.0.0.1` or `[::1]`. See
[Run behind a reverse proxy](reverse-proxy.md) to set up HTTPS. Through a central, the chat
installs only when the central
[gives each node its own origin](set-up-a-central.md#give-each-node-its-own-origin).

The service worker caches the page files. The chat needs a connection to the node. After an
update, the browser can show the previous page once before it loads the new version. A signed-out
browser can show an empty chat while it connects and opens the sign-in page.
