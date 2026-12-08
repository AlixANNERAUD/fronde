# 0008. The ladder for outside services

Status: Accepted (2026-12-08)

## Context

Outside services differ widely. Some publish an official MCP server, some an official API, some
only the private web API their own pages call, and some nothing usable at all.

## Decision

Access to an outside service follows a ladder, from the most stable to the most fragile:

1. An official MCP server, added as an upstream source.
2. An official API token, stored as a Service.
3. The private web API of the site, used through the browser extension (the browser as the
   gateway) or a "Copy as cURL" card.
4. Page driving.

The browser path is a WebExtension for Chrome, Edge, Firefox and Zen, paired by a one-time code,
with optional permissions per site and without `chrome.debugger`.

## Consequences

Good: the most stable path is always tried first, and the person signs in once in their own
browser. Bad: the extension must be maintained for four browsers, and the lower rungs of the
ladder are the most fragile.
