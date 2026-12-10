# Install the Fronde browser extension

The extension lets your node use a site from your own browser: with your session, on your
computer, for the sites that you allow. It works in Chrome and Edge (116 or later), Firefox (140
or later) and Zen.

## From the chat, in Firefox and Zen

This path needs a [signed package](publish-the-browser-extension.md#give-the-package-to-your-node)
on your node.

When your node needs the browser and none is connected, the chat shows the card **Installer
l'extension Fronde**.

1. On the card, select **Installer pour Firefox ou Zen**, and accept the browser's prompt. The
   extension opens its first page.
2. Go back to Fronde and select **Appairer ce navigateur**. A tab shows a pairing code.
3. On that tab, select the Fronde icon in the toolbar. The extension fills in the address of your
   node and the code. Check the address, then select **Appairer**.

The card closes when the browser is connected.

Without a card, open `/auth/browser/setup` on your node.

If Zen or Firefox shows no icon in the toolbar, select the extensions button, then **Fronde**.
A tab in a container can fail to download the package. Use a tab without a container.

## By hand

Use this path for Chrome and Edge, or for a node without a signed package. The extension is not
in the Chrome Web Store yet.

### Build it

In a checkout of the repository:

```sh
mise install
mise run extension-build
```

The result is `extension/dist/chromium` (Chrome, Edge) and `extension/dist/firefox` (Firefox,
Zen).

### Load it

| Browser | Steps |
| --- | --- |
| Chrome | Open `chrome://extensions`, turn on **Developer mode**, select **Load unpacked**, choose `extension/dist/chromium`. |
| Edge | Open `edge://extensions`, turn on **Developer mode**, select **Load unpacked**, choose `extension/dist/chromium`. |
| Firefox, Zen | Open `about:debugging#/runtime/this-firefox`, select **Load Temporary Add-on**, choose `extension/dist/firefox/manifest.json`. |

Firefox and Zen remove a temporary add-on when they close. For a permanent installation, sign the
package: [Publish the browser extension](publish-the-browser-extension.md).

### Pair it with your node

1. Open `/auth/browser` on your node and select **Créer un code**. The code works once, for ten
   minutes.
2. On that tab, open the extension from the browser's toolbar. It fills in the address of your
   node and the code. Select **Appairer**.

You can also type both: the address of your node (`http://127.0.0.1:8484` for a node on this
computer) and the code.

An address other than this computer must use `https`. Behind a
[reverse proxy](reverse-proxy.md), the proxy must pass WebSocket upgrades on `/ws/browser`.
Through a [central](../reference/central.md), type the address of your node: the extension does
not connect to a central.

An extension that is already paired takes no code from a page. Select **Dissocier ce navigateur**
first.

## Answer its requests

The extension has no access to any site after the installation. At installation, the browser says
that the extension can block content on any page: it uses this to keep its own requests on the
sites that you allowed. When your node needs something, a
number appears on the extension's icon and the browser shows a notification. Open the extension:

| Request | What your click does |
| --- | --- |
| Access to a site | The browser asks you to allow that one site. |
| Connect a service | Opens the site in a window marked "Fronde". Sign in as usual, then open the extension again and select **C'est fait**. |
| Copy cookies | Sends that service's cookies to your node, so that it can work while the browser is closed. A site, a bank in particular, can refuse them from another address. |
| Give your tab | Lets Fronde read and drive the tab that you look at. The browser asks to allow its site when needed. |
| Screenshots | Asked once. The browser asks for access to all sites, because it captures a tab only with it. The extension still acts only on the sites that you allowed. |

The extension acts only in the tabs that it opened, in the sign-in windows that its clicks open,
and in the tabs that you [give it](connect-a-service-in-the-browser.md#give-fronde-a-tab). While
it owns a tab, it keeps a record of its requests, with passwords, tokens and cookies replaced by
placeholders.

## Remove access

- One site: open the extension, **Sites autorisés**, then **Retirer**.
- Everything: **Dissocier ce navigateur**. This deletes the pairing and the site permissions. If
  the node was not connected at that moment, also remove the device on the node.
