# Browser extension

The browser extension is a standalone project in `extension/` of the repository. Its protocol with
the node is [PROTOCOL.md](https://github.com/AlixANNERAUD/fronde/blob/main/extension/PROTOCOL.md):
pairing, the gateway `fetch`, site permissions, sign-in, cookie export, page driving and the
network record.

The extension connects to `/ws/browser` on the node. Both must support protocol version 3.
See [Browser devices](browser-devices.md) for pairing and tool use.

After the installation, the extension opens its first page, which leads to pairing. In Firefox and
Zen, its button starts in the toolbar.

The extension owns the tabs that it opens, the tabs that its clicks make a page open, and the
tabs that you give. It records and drives no other tab. Each owned tab shows its state, and you
can pause it or take it back. See
[See and pause what Fronde does](../how-to/connect-a-service-in-the-browser.md#see-and-pause-what-fronde-does)
and [Owned tabs](https://github.com/AlixANNERAUD/fronde/blob/main/extension/PROTOCOL.md#owned-tabs).

## Browsers

| Browser | Minimum version | Package |
| --- | --- | --- |
| Chrome, Edge | 116 | `extension/dist/chromium` |
| Firefox, Zen | 140 | `extension/dist/firefox` |

## Permissions

| Permission | Use |
| --- | --- |
| Optional host permissions | Asked for one site at a time. All sites only for screenshots. |
| `activeTab` | Reads the pairing code, and the address and title of the tab that the person can give, on the tab on which the person opens the extension. |
| `storage` | The node's address, the device token, the allowed origins. |
| `alarms` | Reconnects after the browser stopped the background page. |
| `notifications` | Says that a request waits for the person. |
| `scripting` | Page driving, the response record and the state pill, in the owned tabs. |
| `webRequest` | The request record of the owned tabs. |
| `webNavigation` | The address of each owned tab, and the tabs that a page of an owned tab opens. |
| `declarativeNetRequest` | Sets `Origin` and `Referer` on the gateway's requests, and blocks their redirects to sites that are not allowed. The browser says at installation that the extension can block content on any page. |
| `cookies` | The cookie export that the person confirms. |
| `downloads` | Reads the file that a click downloads. |
| `tabGroups` | The "Fronde" tab group. |

## What it stores

| Where | Content | Lifetime |
| --- | --- | --- |
| `storage.local` | Node address, device identifier and token, allowed origins | Until unpaired |
| `storage.local` | The corner of the state pill | Until the extension is removed |
| `storage.session` | Owned tabs and their pause, the secret values behind placeholders, the secrets that `browser_type` typed | Until the browser closes |
| Memory | The network record (last 500 requests, at most 16 Mi characters) | Until the browser stops the extension |

## Checks in Firefox and Zen

No automated test runs the extension in Firefox. On 2026-12-08, a run by hand drove the build in
headless Firefox ESR 153 with a new profile, a stand-in node and a local `http` site. The
extension's manifest granted the access to all sites. These three points held there. They are not
verified on a real site, with the browser's own permission prompt, or in Zen:

1. A `declarativeNetRequest` rule with `initiatorDomains` set to the host of the `moz-extension`
   address matches the extension's own requests. The gateway then sets `Origin` and `Referer`,
   and blocks a redirect to a site that is not allowed.
2. A gateway request with `credentials: "include"` sends the cookies of the site, with Total
   Cookie Protection on.
3. The event page stays alive while its WebSocket is open (100 seconds in the run).

To check them, from the root of the repository:

1. Run `mise run extension-build`.
2. In a first terminal, run `npm run --prefix extension stand-in-node`.
3. In a second terminal, run `npx web-ext@10.9.0 run --source-dir extension/dist/firefox`.
   Firefox starts with a temporary profile and loads the extension. For Zen, add
   `--firefox=<path of the Zen program>`.
4. Open the extension, keep the address `http://127.0.0.1:8484`, type any code and select
   **Appairer**.
5. For point 1, type each line in the first terminal. After the first line, select **Autoriser**
   in the extension.

   ```json
   {"type":"permission","service":"check","origin":"https://httpbin.org"}
   {"type":"fetch","service":"check","method":"POST","url":"https://httpbin.org/anything"}
   {"type":"fetch","service":"check","method":"GET","url":"https://httpbin.org/redirect-to?url=https://example.com/"}
   ```

   The second answer shows `"Origin": "https://httpbin.org"`. The third answer is
   `origin_not_permitted` with the origin `https://example.com`.
6. For point 2, send a `sign_in` request for a site where you have an account. Sign in, then
   select **C'est fait**. Send a `fetch` request for an address of that site that needs the
   session. The answer shows your data, not a sign-in page. The first terminal prints it.

   ```json
   {"type":"sign_in","service":"check","url":"https://<site>/<sign-in page>"}
   {"type":"fetch","service":"check","method":"GET","url":"https://<site>/<private address>"}
   ```

7. For point 3, close the extension and wait 5 minutes. The first terminal shows no new
   connection. Then this request gets an answer at once:

   ```json
   {"type":"page","action":"tabs"}
   ```

## Limits

- One node at a time.
- A browser that blocks pop-ups can refuse a window that a click of Fronde opens with
  `window.open`. Allow pop-ups for the site, or open the window yourself and give its tab.
- A gateway request and a response body are at most 8 MiB.
- Cookies of private windows and of Firefox containers are not used.
- A secret that has an unusual name stays visible in the network record. A secret that
  `browser_type` typed from a `secret_ref` is replaced in every result, whatever its name. See
  [Secrets typed in a web page](../explanation/security.md#secrets-typed-in-a-web-page) for what
  this does not cover.
- Responses of page loads, form posts, workers and WebSockets are not recorded.
- Page driving reaches the top frame of a page only.
