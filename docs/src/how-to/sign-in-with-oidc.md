# Sign in to a central with OpenID Connect

Use this to let someone sign in to their existing Fronde account with ZITADEL or another
OpenID Connect (OIDC) provider. It does not sign in an agent, add people or pair machines.

## Prepare the central

1. [Give each node its own origin](set-up-a-central.md#give-each-node-its-own-origin).
   OIDC requires `secure_cookie = true` and `node_domain`. On a shared origin a node's page
   could act as the central. Give the provider its own host, distinct from the central and
   every node. A different port or path does not isolate cookies.
2. Forward the original `Host`, including a non-default port. Do not log query strings,
   headers or bodies for the sign-in routes at the proxy: the callback contains a temporary
   code. Do not cache these routes.
3. Give the central outbound HTTPS access to the issuer. Its operating system or container must
   have a current CA trust store (for example, Debian's `ca-certificates`). For a private issuer,
   add the issuing CA to that store. Do not disable certificate checks.
4. [Add the person](set-up-a-central.md#3-add-the-people) if needed. Keep their local password
   safe. Password sign-in still works, including when the provider is down. Enabling OIDC
   does not enforce the provider's MFA on the password form.

## Register an application

The automated tests use a local HTTPS provider and signed test tokens, not a live ZITADEL instance.
In [ZITADEL](https://zitadel.com/docs/guides/integrate/login/oidc/login-users), create a **Web**
application in a dedicated project and choose **PKCE**. Use the issuer for your instance,
whether hosted or self-hosted. For another provider, register a public client with authorization
code, S256 PKCE, no client secret and RS256 ID tokens. See the [provider requirements](../reference/central.md#openid-connect).

Register exactly this redirect URI, replacing the host with `node_domain`:

```text
https://fronde.example.org/central/oidc/callback
```

Include the port after the host if the public port is not 443. Do not register a wildcard or a
node's address. Copy the application **client ID**, not a secret.

## Link the person

Get the exact subject identifier (`sub`) for this client from the provider's administrator.
Never infer it from an email address or display name. If the provider uses pairwise subjects,
the same person can have a different identifier in another application.

Add to `central.toml`, replacing the example values:

```toml
[oidc]
issuer = "https://login.example.org"
client_id = "fronde-client-id"
# public_port = 8443
# trusted_audiences = ["project-id"]

[oidc.subjects]
"subject-from-the-provider" = "alice"
```

[ZITADEL can include project and client IDs in the audience](https://zitadel.com/docs/apis/openidoauth/claims).
If the ID token has extra audiences, list only those you trust in `trusted_audiences`. The client
ID itself is always required. Do not put codes, tokens or passwords in this file.

Restart `fronde-central`. Open `https://fronde.example.org/central/sign-in` in a fresh browser
window. Choose **Se connecter avec mon fournisseur d’identité**. After sign-in, check the name on
**Mes machines**. If it fails, check the exact issuer (including any path or final slash),
redirect URI, subject, audiences and server clock. Start again in the same browser; each attempt
works only once, for five minutes.

## Revoke access

Remove the mapping and restart the central before reusing a name or changing issuer. A change at
the provider does not end an existing Fronde session. To invalidate all of a person's sessions,
also [reset their local password](../reference/central.md#command-line) or remove the person if
you intend to remove their nodes. Signing out of Fronde does not sign out of the provider.
