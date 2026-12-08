# Service gateway and writes

A service groups one or more HTTP origins under one name. An origin is a scheme, host and
optional port. The owner approves each origin in a setup card. Each host and optional port in a service identifies one origin. Fronde sends the saved
credentials only to that origin. Each setup card replaces the credentials for one origin.
An API token and a copied browser request are two ways to fill that card.

Use the most stable interface available. Add an official MCP server as an upstream source
when one is available. The next option is the official API with a token. For a private web API, copy an authenticated request as cURL.
Page driving is the last option.

Register a published schema with `fronde service schema` to make its operations available
in `fronde search` and `fronde describe`. See [Index service operations](../how-to/index-service-operations.md).

## Call an origin

Use the origin's host and port in the gateway path. The path after the host and the request
query go to the origin. For example, for the `inventory` service with origin
`https://api.example.org`:

```sh
curl -H "Authorization: Bearer $FRONDE_HUB_TOKEN" \
  "$FRONDE_SERVICES/inventory/api.example.org/items?limit=10"
```

Thread processes get `FRONDE_SERVICES` from the node. It contains the base URL with `/s` appended.
The bearer token authenticates the gateway call. Fronde sends the saved service credentials
to the origin. Prefer a bearer header because tools such as access logs can record the path.
A service can use plain HTTP for a local origin. Credentials over plain HTTP require
loopback. Fronde checks resolved addresses before connecting and blocks link-local and
cloud metadata addresses.

## Approve a batch

A service with `read_only` allows `GET` and `HEAD`. Set this policy with `--bank` for a bank.
The default policy, `lease`, requires the thread to dry-run its batch, write a plan and ask
the owner to approve the maximum number of writes. A lease lasts 30 minutes from approval.
Fronde spends one write before it forwards each request, including requests that fail after
that point. The `allow` policy permits writes without a lease.

Use `fronde lease inventory --plan plan.md --max 300` to show the plan.
If the owner approves, the lease replaces any earlier lease for this thread and service.
Adding an origin or changing the policy or connection method closes existing leases.

## Inspect or undo writes

The journal records the time, thread, service, method, host, path and status of authenticated
write attempts with a valid gateway route. It records the initial 16 KiB of each streamed
body. UTF-8 bodies use plain text. Other bodies start with `base64:` and use Base64.
A UTF-8 body that starts with `base64:` or `text:` gains a `text:` prefix. Bodies that the
gateway did not read are empty. Fronde reads at most one second of a refused upload.
A status of `null`
indicates that Fronde did not finish the journal entry. An outside client's thread is
`null`. Headers and query strings have no journal fields. The gateway masks literal echoes
of configured credentials and requires identity response encoding when credentials are set.

Export the journal with `fronde journal inventory`. Backups and undo scripts depend on the
service. Export affected data before a write batch if the service needs a backup. Use the
journal to recover the affected operations and prepare an undo dry run.
