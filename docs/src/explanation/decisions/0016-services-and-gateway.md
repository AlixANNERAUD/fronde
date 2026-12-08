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

Route requests through the node. Authenticate the caller with its hub token and forward
each request to an allowed origin. Send credentials only to that origin. Use the existing
origin rules to select permitted network addresses. Use HTTPS for credentials except on
loopback. Store the connection method so a later browser transport can use the same
service record and gateway route.

Use an explicit import for published OpenAPI documents and GraphQL introspection results.
Keep the operation catalogue with its origin. Search returns operation names. Describe
returns the inputs and gateway path. The caller constructs and sends the request.

Treat GET and HEAD as reads. Use a write lease by default. Select the read-only policy
when the caller identifies a bank. A lease belongs to one thread and one service and
expires after 30 minutes. Approve a plan and a maximum number of writes on one card.
Use a database transaction to spend each write before forwarding it.

Record write attempts in the same database. Keep their method, destination, status and
capped bodies. Export the journal as JSON Lines. Keep backup and undo procedures in
service-specific skills.

## Consequences

The owner can enter a credential once. Scripts can discover operations and run a batch
through the same gateway. Schema updates require a new import. A failed request can
spend part of a lease because it can reach the service before the connection fails.
An interrupted response can leave the journal with only part of its body.
