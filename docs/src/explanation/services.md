# Service gateway and writes

An origin is a scheme, host and optional port. A service groups one or more origins under
one name. The owner approves each origin in a setup card. The host and optional port identify
the origin within the service. Fronde sends saved credentials only to that origin. Use an
API token or a copied browser request to replace the credentials for one origin.

Use the most stable interface available. Add an official MCP server as an upstream source
when one is available. The next option is the official API with a token. For a private web API, copy an authenticated request as cURL.
You can also [connect the service in the browser](../how-to/connect-a-service-in-the-browser.md).
The browser uses its own session for gateway requests. Page driving is the last option.

Register a published schema with `fronde services schema` to make its operations available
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

## Credential lifetime

When you give a service a credential, the card asks how long Fronde keeps it. The choices are
`24 h`, `30 jours` and `Toujours` (until you remove the service). One choice is already selected.

| Credential | Selected first | Reason |
| --- | --- | --- |
| API token | `Toujours` | The service sets the expiry of its token, and you can revoke it there. |
| Copy as cURL | `30 jours` | The command holds a browser session, which gives full access to your account. |
| Browser cookie export | `30 jours` | The same reason. |

`--expires <n>h|<n>d` on `fronde services add` and `fronde services export-cookies` adds that
lifetime to the card and selects it. You make the final choice on the card.

The lifetime decides where Fronde keeps the credential, as for other secrets (see
[Stored secrets](security.md#stored-secrets)):

- 24 hours or less: in memory only. Fronde never writes the value to disk. A restart loses it.
  The database keeps only the expiry time, so that Fronde can say that the credential is gone.
- Longer, or no end: encrypted in `fronde.db`. Fronde does not use an expired credential, and
  deletes it.

A new credential replaces the earlier one for the same origin, whatever its lifetime was.
`fronde services ls` and **Mes connexions** show when each credential expires.

A request to an origin whose credential expired or is gone fails with `502`. Fronde does not
send it without the credential, and a write does not use up the lease. The error names the
command to run. Run the same setup again, with the same `--credential` and `--header` options.

A browser session cookie has no expiry of its own. Fronde stops using it 24 hours after the
export, also when you keep the export for longer. A cookie with its own expiry ends then.

## Approve a batch

A service with `read_only` allows `GET` and `HEAD`. Set this policy with `--bank` for a bank.
The default policy, `lease`, requires the thread to dry-run its batch, write a plan and ask
the owner to approve the maximum number of writes. A lease lasts 30 minutes from approval.
Fronde spends one write before it forwards each request, including requests that fail after
that point. The `allow` policy permits writes without a lease.
If the gateway reports that a write may have applied, check the service state before you send
it again.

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
`null`. The path includes the query string. The journal stores the upstream status
when the service responds and the gateway status when the gateway refuses the call
or cannot reach the service. There are no separate fields for headers.
Response bodies keep their upstream encoding. A service can expose private data in
its response, including credentials that it echoes.

Export the journal with `fronde journal inventory`. Backups and undo scripts depend on the
service. Export affected data before a write batch if the service needs a backup. Use the
journal to recover the affected operations and prepare an undo dry run.

## Proposal: approve one routine preview

**Not available today.** Fronde can
[preview a saved comparison](../how-to/use-the-settings-page.md#preview-a-saved-comparison)
but keeps no preview history. Saving a rule or granting a service lease would
not approve the changes in a routine.

Each simulation would get a new run ID and a private, immutable plan. Only the
owner could approve the latest run, once. A read-only result needs no write
approval. A new simulation never inherits one.

Under one lock, the writer would claim the approval, read fresh inputs and
compare the new plan with the approved one. Check the owner, node, routine
revision, scope, overrides and every change: target, amount in minor units,
currency and evidence revision. A: 30, B: 70 differs from A: 70, B: 30 even
though the total is the same. Ignore only the calculation time and display
order of independent changes. Keep duplicates. Missing or changed inputs make
the approval stale. Start a new simulation instead of replacing the approved plan.

Record intent before sending the checked changes. Do not recalculate them at
send time. A crash after intent, a lost reply or an HTTP success without an
independent check leaves the outcome unknown.
Block further attempts until the service state is verified. Never infer success,
failure or rollback from the gateway journal. The owner's summary would show
the node, state, **planned** count and a reference to the original run, without
copying private inputs, credentials or request bodies.

Run `python3 docs/contracts/test_routine_preview.py` with Python 3.10+.
These synthetic examples stop at intent. They do not test storage, concurrency,
a connector or recovery after a real crash.
