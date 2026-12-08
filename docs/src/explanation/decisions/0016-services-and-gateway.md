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
loopback. Keep `via = "browser"` available for a later browser transport to use the same
service record and gateway route. Return redirects to the caller and rewrite same-origin
destinations to gateway paths.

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
credentials in one transaction. Keep its write journal.

## Consequences

The owner can enter a credential once. Scripts can discover operations and run a batch
through the same gateway. Schema updates require a new import. A failed request can
spend part of a lease because it can reach the service before the connection fails.
An interrupted response can leave the journal with only part of its body.
The gateway passes response bodies through, including their encoding. A service that echoes a
credential in a response gives it to the caller, and the write journal can retain that echo.
The gateway discards `Set-Cookie` headers. The node does not persist refreshed cookies yet.
