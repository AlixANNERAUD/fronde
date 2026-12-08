# 0003. Web sign-in on a node

Status: Accepted (2026-12-08)

## Context

The web chat needs to know who is talking to it, but a node serves one person, so a full
sign-in with names and sessions is more than it needs.

## Decision

`[web] auth = "none"` is allowed only when the server binds a loopback address. Otherwise the
node requires one password. A correct sign-in sets a stateless cookie: an HMAC of the password
under a key derived from `server.token`. Changing the password or the token signs the person
out. There is no session table. The node checks one sign-in attempt at a time, and a wrong
password waits one second before it is refused. A `[web] password` that is the same value, file
or variable as `server.token` is refused.

## Consequences

Good: nothing is stored about the session, and a password change signs out every open page at
once. Bad: rotating `server.token` also signs everyone out, and the limit of one wrong guess a
second is the only slowdown for guessing. Someone who keeps guessing keeps the check busy and
can stop the owner from signing in meanwhile; pages that already have the cookie keep working.
