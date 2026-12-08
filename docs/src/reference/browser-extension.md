# Browser extension

The browser extension is a standalone project in `extension/` of the repository. Its protocol with
the node is [PROTOCOL.md](https://github.com/AlixANNERAUD/fronde/blob/main/extension/PROTOCOL.md):
pairing, the gateway `fetch`, site permissions, sign-in, cookie export, page driving and the
network record.

The node side of the protocol, the endpoint `/ws/browser`, is not implemented yet.

## Browsers

| Browser | Minimum version | Package |
| --- | --- | --- |
| Chrome, Edge | 116 | `extension/dist/chromium` |
| Firefox, Zen | 140 | `extension/dist/firefox` |

## Permissions

| Permission | Use |
| --- | --- |
| Optional host permissions | Asked for one site at a time. All sites only for screenshots. |
| `storage` | The node's address, the device token, the allowed origins. |
| `alarms` | Reconnects after the browser stopped the background page. |
| `notifications` | Says that a request waits for the person. |
| `scripting` | Page driving and the response record, in the extension's own tabs. |
| `webRequest`, `webNavigation` | The request record of the extension's own tabs. |
| `declarativeNetRequest` | Sets `Origin` and `Referer` on the gateway's requests, and blocks their redirects to sites that are not allowed. The browser says at installation that the extension can block content on any page. |
| `cookies` | The cookie export that the person confirms. |
| `downloads` | Reads the file that a click downloads. |
| `tabGroups` | The "Fronde" tab group. |

## What it stores

| Where | Content | Lifetime |
| --- | --- | --- |
| `storage.local` | Node address, device identifier and token, allowed origins | Until unpaired |
| `storage.session` | Owned tabs, the secret values behind placeholders | Until the browser closes |
| Memory | The network record (last 500 requests, at most 16 Mi characters) | Until the browser stops the extension |

## Limits

- One node at a time.
- A gateway request and a response body are at most 8 MiB.
- Cookies of private windows and of Firefox containers are not used.
- A secret that has an unusual name stays visible in the network record.
- Responses of page loads, form posts, workers and WebSockets are not recorded.
- Page driving reaches the top frame of a page only.
