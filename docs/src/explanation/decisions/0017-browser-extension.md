# 0017. The browser extension

Status: Accepted (2026-12-08)

## Context

Some outside services have no MCP server and no official API. The access ladder
([0008](0008-access-ladder.md)) then uses the private web API of the site, or drives its pages.
Both need a browser where the person is signed in.

A browser on the server needs the person to sign in there. Passkeys, Google sign-in and two-factor
sign-in often fail in such a browser. A bank can bind a session to the device and the IP address of
the person. The node would also keep the sessions of all sites.

## Decision

### An extension, not a browser on the server

Fronde uses a WebExtension (Manifest V3) in the browser of the person. One TypeScript project in
`extension/` builds it for Chrome, Edge, Firefox and Zen. It does not use `chrome.debugger`,
because Firefox does not have it. Fronde runs no browser on the server.

### WXT builds the extension

[WXT](https://wxt.dev) builds both browser families, writes the manifests and packages them. A
small script on Vite did the build before. The extension must now go to the Chrome Web Store and
to addons.mozilla.org. WXT adds the packages, the sources archive that Mozilla asks for and the
upload to the stores (`wxt submit`), which the script would need as new code. The output is not
minified, for the store review.

### Protocol and pairing

The extension opens a WebSocket to the node (`/ws/browser`). The node never connects to the
extension. `extension/PROTOCOL.md` defines the messages.

The extension pairs once, with a one-time code that the node shows. The node then gives a device
token. The node keeps a hash of the token and can revoke the device. A node that is not on
loopback must use `https`. Protocol version 2 separates cancellation from sign-in confirmation.
The node sends `confirm_sign_in` only after a person confirms on its card. The extension keeps
the tab out of recordings and page commands until the person confirms on either interface.
It ignores a node confirmation that arrives before the extension offers confirmation.

### Install and pairing from the chat

Added on 2026-12-10.

The node serves a signed Firefox package that the owner gives it. The node signs nothing. A signing
key on a node would let the node change the code that runs in the browser.

The extension takes the pairing code from the node's page with `activeTab`: the person opens the
extension on that page, checks the address and confirms. The other ways need more:

- A content script or `externally_connectable` needs the address of the node at build time, or a
  host permission that the person has not given yet. Firefox has no `externally_connectable` for
  web pages.
- The `webNavigation` permission shows the extension the addresses that the person visits, but
  reading the page then needs a permission prompt for the host.

The address of the node is the address of the tab. So a page can only offer to pair with its own
origin. A paired extension takes no code from a page.

The cost is one click on the toolbar icon. Chrome and Edge keep the manual installation until the
extension is in the Chrome Web Store.

### A gate in two parts

The extension acts on an origin only when both conditions are true:

1. The person approved this origin in the extension.
2. The browser holds the host permission for this host.

The extension asks for one origin at a time. The gate applies to gateway requests, to each redirect
hop of these requests, to page driving and to the network record. Session rules of
`declarativeNetRequest` block the redirects. The extension asks for the `declarativeNetRequest`
permission, because `declarativeNetRequestWithHostAccess` cannot block a host without host
permission.

### Access to all sites only for screenshots

The browser captures a tab only with the permission for all sites (`<all_urls>`). The extension
asks for it at the first screenshot, not at installation. This permission approves no origin: the
first condition of the gate still applies.

### File results

The extension sends screenshot and download bodies as Base64. The node sends the body
in the structured MCP result only to the command-line client. Other clients receive the
command to run in the text result before the browser takes any action. The command-line
client saves the bytes on the caller's machine and prints the path.

### Placeholders

The network record replaces secrets with placeholders, such as `{{fronde:authorization}}`. The
extension keeps the values in memory and puts them back only in a request to the same origin. A
value that a page reports is kept only when the browser also saw the request and the request goes
to the origin of that page.

### No automated test in Firefox

The automated end-to-end test runs in Chromium only, because Playwright cannot load an extension
in Firefox. The checks in Firefox and Zen are done by hand
([Browser extension](../../reference/browser-extension.md)). The repository has no continuous
integration workflow, so `mise run extension-test` runs by hand too.

## Consequences

Good: the person signs in once, in their own browser. Requests come from their device and their IP
address. The session renews itself. The node needs no cookie for this path.

Bad: the browser must be open for these services. The extension must be maintained for four
browsers, and only one of them has an automated test. The browser says at installation that the
extension can block content on any page.

Placeholders keep secrets out of the record. They do not hide them from the node: the extension
does not redact what a `fetch` request returns. `extension/PROTOCOL.md` lists the other limits.
