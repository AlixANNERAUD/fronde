# Connect a service in the browser

1. Install the Fronde extension in Chrome, Edge, Firefox or Zen.
2. Sign in to your node. Open **Mes connexions** and select **Navigateurs**, or open
   `/auth/browser` on the node. Select **Créer un code**.
3. Enter the node address and code in the extension. Select **Appairer**. Use HTTPS for a
   remote node. You can use HTTP for a node at `localhost` or a loopback address.
4. Ask Fronde to connect the service, or run this command from a thread:

   ```sh
   fronde services connect inventory --start https://inventory.example.org/sign-in
   ```

5. Open **Connecter inventory** in the extension. Allow the site and sign in in the Fronde
   window. When you are signed in, confirm in the extension or on the card in the chat.

For a bank, add `--bank` to set the service to read-only. Use `fronde services ls` to
find the host and port for the gateway. If several browsers are connected, copy the device
identifier from `/auth/browser` and pass `--device <identifier>`. The command returns
the tab number after confirmation. If the service uses a direct connection, confirmation
switches it to the browser. To add an API origin to the service, run this command:

```sh
fronde services add <service> --origin <url> --credential none
```

## Give Fronde a tab

Fronde drives only its own tabs: the tabs that it opens, and the sign-in windows that its clicks
open. It does not drive a tab that you open. To give it one:

1. Go to the tab.
2. Open the extension and select **Confier cet onglet à Fronde**.
3. If the browser asks, allow the site. The site then shows in **Sites autorisés**.

Fronde can also ask for the tab that you look at. A number then appears on the extension's icon.
Open the extension: it shows who asks, why, and the tab that you would give. Select **Confier cet
onglet** or **Refuser**. Go to another tab first if the wrong one shows.

To take a tab back, open the extension and select **Reprendre la main** next to the tab. Fronde
deletes its record of the requests of that tab. It keeps the passwords and tokens that it replaced
by placeholders until the browser closes. Fronde never closes a tab that you gave.

A tab that you give stays yours to navigate. Fronde keeps it until you take it back, close it,
unpair or close the browser, on each allowed site that you visit in it.

## See and pause what Fronde does

Each tab of Fronde shows a small pill in a corner of the page:

| Pill | Meaning | Badge of the toolbar icon |
| --- | --- | --- |
| **Fronde observe** | Fronde records the network requests of the tab. | Blue `●` |
| **Fronde agit** | Fronde clicks, types or navigates in the tab. | Orange `▶` |
| **En pause** | You paused the tab. | Grey `II` |

A tab that Fronde neither observes nor drives has no pill, for example a sign-in tab before you
confirm. The observe and act pills do not show on a site that you did not allow. A paused tab
keeps its pill on every site. While a request waits for
you, the badge shows the number of requests instead of the symbol.

To stop Fronde on one tab:

1. Select **Pause** on the pill, or next to the tab in the extension popup. To stop Fronde for
   good on that tab, select **Reprendre la main** in the popup.
2. Do what you want in the tab. Fronde records nothing and refuses all commands for it. It
   tells the agent to ask you to resume.
3. Select **Reprendre** to let Fronde continue.

A pause does not stop requests that the node sends through the gateway, or other tabs. Select
**⇄** to move the pill to the other corner. If a page covers the pill or blocks its buttons, use
the popup.

## Give the node access when the browser is closed

1. Open the paired browser. Run `fronde services export-cookies inventory`.
2. On the card in the chat, select how long Fronde keeps the cookies: `24 h`, `30 jours` or
   `Toujours`. `30 jours` is selected first. Select **Continuer**.
3. Approve the export in the extension.

Fronde uses the exported cookies when no browser is connected. A site can reject the
cookies when they come from the node's address. Export the cookies again when they expire.
Cookies kept for `24 h` are in memory only, so export them again after a restart of the node.
A session cookie stops working 24 hours after the export, whatever you chose. See
[Credential lifetime](../explanation/services.md#credential-lifetime).

## Revoke a device

Go to `/auth/browser` and select **Révoquer** next to the device.
