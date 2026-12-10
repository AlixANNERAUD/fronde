# Browser devices

The extension opens a WebSocket on `/ws/browser`. A reverse proxy must pass upgrades
on this path. The extension connects to the node's address. A
[central](central.md) does not relay this WebSocket. A pairing code lasts ten minutes and works once. Creating a code replaces
the previous code. Fronde stores the device identifier, name, browser, extension version
and token digest in `fronde.db`. Revocation closes the connection and rejects later
connections from that device.

## Install card

When a call needs the browser and none is connected, the chat shows one install card for each
conversation. In Firefox and Zen, the card installs the
[signed package](../how-to/publish-the-browser-extension.md#give-the-package-to-your-node). In
other browsers, and without a package, it links to the manual steps. **Appairer ce navigateur**
creates a code. The card closes when a browser connects. A card that you close appears again at
the next call that needs the browser.

## Service transport

A service configured with `via = "browser"` uses the browser's session. The extension asks
the owner to approve each origin. If several devices are connected, set the
`Fronde-Browser-Device` header to the device identifier. Fronde applies the same write
policy and journal for both transports. It spends a write after site permission and before
sending the request. If the browser fails after dispatch starts, the gateway and the
journal tell you to check whether the site applied the write before you send it again.

Browser requests and response bodies have an 8 MiB limit. A partial response carries
`Fronde-Response-Truncated: true`. The extension follows redirects within its own list of
approved sites. Fronde checks the final response origin against the service's origins.
The check occurs after the browser has sent the redirected request. If an allowed service
origin needs permission, Fronde asks for it and retries a read once. If the response includes
a same-origin `Location` header, Fronde rewrites it to a gateway path.

If a paired browser is offline and no exported cookie matches, Fronde displays a card in
the chat and its request tray. The card is the only notice the node sends. If there is no
paired browser, the gateway directs you to `/auth/browser`.
The gateway shows no install card.
The gateway can use a matching exported cookie when the browser is offline. Requests
that select a device or use a site Authorization header or a browser placeholder require
a connected browser. If the site returns `401` with an exported cookie, export the cookies
again. Exported cookies are sealed for each service origin. Fronde checks domain,
path, expiry and the Secure attribute before it sends a cookie. Exported session cookies
expire after 24 hours. Fronde cannot renew exported cookies and does not apply browser
SameSite rules to direct requests. Cookie export reports the number of values dropped and
lists remote HTTP origins that it skips. Removing the service also removes its exported cookies.
If the gateway reports that a write may have applied, check the service state before you send
it again. This applies to writes sent through the browser or directly, with or without an
exported cookie.

Open the sign-in tab in the extension and complete the sign-in. When the popup offers
confirmation, confirm in the chat or in the extension to make the tab available to page tools.
If you clicked the chat card too early, confirm in the extension. Use protocol version 3 on
both the node and the extension.

## Page actions

Page tools reach only the tabs that Fronde owns (see [Tools](tools.md#browser)). Page tools such as `browser_click` and `browser_type` bypass the service write policy and
journal. The extension still checks the origin permission. `browser_type` accepts either plain
`text` or a `secret_ref` from `user_secret` (see [Tools](tools.md#browser)). If the browser
disconnects or times out after a click or form submission, check the page before you send the
action again.

Use `fronde describe browser_open` or `fronde ls browser` to inspect the available tools.
For example:

```sh
fronde run browser_open --json '{"url":"https://inventory.example.org/"}'
fronde run browser_snapshot --json '{"tab":42,"mode":"accessibility"}'
fronde browser requests --tab 42 --after 0 --limit 100
```

Use the tab number from `browser_open`. Use the same device for subsequent actions.
Set `device` in the tool arguments when several devices are connected. For
`fronde browser requests`, use `--device`. Use the result's `next` value as `--after`
to read more records. Use `ref` from an accessibility snapshot or a CSS selector for
actions that target an element.

Run `fronde run browser_screenshot` or `fronde run browser_download` with the tool arguments
to save the file in the current directory and print its path. For a download, the command also
prints the MIME type and the site's file name. It selects a local file extension for PDF, PNG,
JPEG, CSV, plain text, JSON, ZIP and HTML. Other downloads have no file extension. With
`--json-output`, the result includes the path and file metadata. Existing files stay in place.

Treat page content and network records as untrusted. The record replaces recognized
secrets with placeholders. A site can use a field name the extension does not recognize.
Keep records private. Use an origin's placeholders only with that origin. For an
Authorization placeholder, put the hub token in the gateway path and the placeholder
in the Authorization header.
