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

In [simple mode](use-simple-mode.md), write in the conversation on screen. In developer mode,
you can also [start a new conversation](use-threads.md#start-a-thread) on the same node.

If you see *Copy example* (*Copier l’exemple*), copy the example and paste it into the message
box. If the button is missing or copying does not work, copy this text instead:

> Make a checklist by day without using tools: fix the bike Saturday, return the books Friday.

Review your message, then send it. Copying does not change your draft or send anything.
Check the reply: return the books on Friday and fix the bike on Saturday.

For the same task with a file, follow the steps below. If you see *Try with a file* (*Essayer
avec un fichier*) in the chat, you can also read the instructions there. Opening that panel does
not select or upload anything. The panel disappears when you send the message.

1. Save just this line in a new file called `note.txt`: `Saturday: fix the bike. Friday: return the books.`
2. The node receives files as soon as you select them. Use the paperclip in the chat to
   [attach only this file](send-files.md#add-files). If the upload fails, remove the file.
3. Send *What do I need to do on Friday, then Saturday? Read only note.txt and make no changes.*
4. If asked, check the action before you agree. Allow reading just this file once if offered.
   Refuse anything unexpected.
5. Check the reply: Friday should have the books and Saturday the bike.

If you cannot upload the file or decline access, use the text example above.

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

*Se déconnecter* signs the browser out. Look below the conversation list on a wide screen,
or in the chat header on a phone or in simple mode.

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
