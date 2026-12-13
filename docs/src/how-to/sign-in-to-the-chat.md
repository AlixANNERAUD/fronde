# Sign in to the chat

A Fronde node runs your agent on one machine for one person. If someone already set up your
node and its AI account, you can start here without a terminal or a configuration file.

## Open an existing node

- **On this computer**, open the [desktop app](install-the-desktop-application.md#first-launch)
  if you use it. It signs you in to its own node. For a local server, open its local address instead.
- **On another machine**, open the HTTPS address you were given. Check the address above
  *Password* before you enter the node's Fronde password. This is not your AI account password.
- **Through Fronde Central**, open the central's HTTPS address instead. Use your central
  account or the identity provider button if offered. If *Mes machines* appears, select
  *Ouvrir* on your machine. If it is missing, check the name at the top and ask the person
  who set up the central to check the link. You do not need the node's password.

If the page does not load, check the address and network. If the machine is offline, ask the
person who set it up to start it, then reload. The central does not queue messages.

## Try a first task

Once the main conversation is connected and empty, choose *Copy example* (*Copier l’exemple*).
If copying is unavailable, select the example text and copy it yourself. Paste it into the
message box, review it and send it. Copying alone does not change your draft or send anything.
Check the reply: the books belong on Friday and the bike on Saturday.

To try the same task with a file instead:

1. Save a text file called `note.txt` with the line `Return books Friday. Fix bike Saturday.`
2. Use the paperclip in the chat to [attach the file](send-files.md#add-files).
   Upload starts when you select it. If it fails, remove the file and attach it again.
3. Send *Turn this note into a checklist by day. Do not change anything.*
4. If asked, check the action before you agree. Allow reading just this file once if offered.
   Refuse anything unexpected. You can paste the example text into the chat instead.
5. Check the reply: Friday should have the books and Saturday the bike.

If the agent needs to sign in, open [*My connections*](use-the-settings-page.md#accounts)
(*Mes connexions*) and check the provider and account on this node. Use the account's
sign-in button if available. If the account is missing or the page asks for a restart,
contact whoever runs this node. Never paste passwords or tokens into the chat.

## Sign in

On a direct connection, the sign-in page (*Connexion*) asks for *Mot de passe*: the password of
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

If the keyboard shrinks the page, you can scroll inside a long draft. The number of pending
requests stays beside their shortcuts. Scroll through the shortcuts and select one to review
a request without answering it.

The service worker caches the page files. The chat needs a connection to the node. After an
update, the browser can show the previous page once before it loads the new version. A signed-out
browser can show an empty chat while it connects and opens the sign-in page.
