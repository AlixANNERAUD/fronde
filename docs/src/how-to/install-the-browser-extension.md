# Install the Fronde browser extension

The extension lets your node use a site from your own browser: with your session, on your
computer, for the sites that you allow. It works in Chrome and Edge (116 or later), Firefox (140
or later) and Zen.

## Build it

In a checkout of the repository:

```sh
mise install
mise run extension-build
```

The result is `extension/dist/chromium` (Chrome, Edge) and `extension/dist/firefox` (Firefox,
Zen).

## Load it

| Browser | Steps |
| --- | --- |
| Chrome | Open `chrome://extensions`, turn on **Developer mode**, select **Load unpacked**, choose `extension/dist/chromium`. |
| Edge | Open `edge://extensions`, turn on **Developer mode**, select **Load unpacked**, choose `extension/dist/chromium`. |
| Firefox, Zen | Open `about:debugging#/runtime/this-firefox`, select **Load Temporary Add-on**, choose `extension/dist/firefox/manifest.json`. |

Firefox and Zen remove a temporary add-on when they close. For a permanent installation, sign the
package: [Publish the browser extension](publish-the-browser-extension.md).

## Pair it with your node

Pairing needs the node side of the protocol, which is not implemented yet (see
[Browser extension](../reference/browser-extension.md)).

1. Get a pairing code from your node. The code works once.
2. Open the extension from the browser's toolbar.
3. Enter the address of your node (`http://127.0.0.1:8484` for a node on this computer) and the
   code. Select **Appairer**.

An address other than this computer must use `https`. Behind a
[reverse proxy](reverse-proxy.md), the proxy must pass WebSocket upgrades on `/ws/browser`.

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
| Screenshots | Asked once. The browser asks for access to all sites, because it captures a tab only with it. The extension still acts only on the sites that you allowed. |

The extension acts only in tabs that it opened. While your node drives such a tab, the extension
keeps a record of its requests, with passwords, tokens and cookies replaced by placeholders.

## Remove access

- One site: open the extension, **Sites autorisés**, then **Retirer**.
- Everything: **Dissocier ce navigateur**. This deletes the pairing and the site permissions. If
  the node was not connected at that moment, also remove the device on the node.
