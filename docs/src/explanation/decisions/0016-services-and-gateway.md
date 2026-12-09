# 0016. Services and gateway

Status: Accepted (2026-12-08)

## Context

A service can publish an HTTP API without an MCP server. A script needs to call that API
without receiving its credentials. The owner needs to approve a batch of writes once and
see what the batch did.

## Decision

Store each service name, its allowed origins and its write policy in the node database.
Use a setup card to collect an API token or a copied cURL command. Read headers and
cookies from the command as data. Use the existing sealed secret store for the credentials
of each origin.

Route requests through the node. Authenticate calls with the hub token in
`/s/<token>/…` or in the `Authorization: Bearer <token>` header on `/s/…`.
Forward each request to an allowed origin. Send credentials only to that origin. Use the existing
origin rules to select permitted network addresses. Use HTTPS for credentials except on
loopback. Use `via = "browser"` for services that use the extension. Return redirects from
direct requests to the caller. Rewrite same-origin destinations to gateway paths.

Use an explicit import for published OpenAPI documents and GraphQL introspection results.
Keep the operation catalogue with its origin. Search returns operation names. Describe
returns the inputs and gateway path. The caller constructs and sends the request.

Treat GET and HEAD as reads. Use a write lease by default. Select the read-only policy
when the caller identifies a bank. A lease belongs to one thread and one service and
expires after 30 minutes. Approve a plan and a maximum number of writes on one card.
Use a database transaction to spend each write before forwarding it.

Record write attempts in the same database. Keep their method, destination including
the query, status and capped bodies. Export the journal as JSON Lines. Keep backup and undo
procedures in service-specific skills. Remove a service, its origins, leases and sealed
credentials, including exported browser cookies, in one transaction. Keep its write journal.

## Consequences

The owner can enter a credential once. Scripts can discover operations and run a batch
through the same gateway. Schema updates require a new import. A failed request can
spend part of a lease because it can reach the service before the connection fails.
An interrupted response can leave the journal with only part of its body.
The gateway passes response bodies through, including their encoding. A service that echoes a
credential in a response gives it to the caller, and the write journal can retain that echo.
The gateway discards `Set-Cookie` headers. The node does not persist refreshed cookies yet.

## Browser transport

The extension opens a WebSocket to the node. Use the signed-in web interface to issue
a single-use pairing code and revoke devices. Store only token digests. Match concurrent
replies to requests on the same connection. Fail outstanding requests on disconnect.
Use an explicit device identifier when several browsers are connected.

Show sign-in confirmation in the chat and in the extension. Close the other request
when the owner confirms. Show an offline card in the chat when the gateway cannot
use a connected device or an exported cookie. The node only posts the card.

Use the same gateway and write policy for browser requests. Check the write lease before
asking the extension for site permission. Spend the write immediately before dispatch.
The extension controls redirects with its list of approved sites. The gateway checks
the final response origin against the service after the request. Rewrite a same-origin
`Location` header relative to the final URL. If a browser read needs permission for a
redirect to another service origin, ask for that permission and retry the read once.

Page tools such as `browser_click` and `browser_type` bypass the service write policy
and journal. The extension's origin permission still applies.

Use the existing sealed credential store for optional cookie export. Keep the cookie's
domain, path, expiry and Secure attribute. A session cookie expires after 24 hours
on the node. Use an export only when the browser is offline and the cookie matches
the target. A request with a site Authorization header or a browser placeholder requires
the extension. This lets a service work offline if it accepts the node's session.
