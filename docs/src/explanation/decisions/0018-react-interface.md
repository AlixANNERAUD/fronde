# 0018. The React interface

Status: Accepted (2026-12-08)

## Context

Decision 0007 makes the web interface a React and TypeScript progressive web app in `interface/`.
The Dioxus interface in `crates/web` stays served until the new one reaches parity. The node
serves one built interface, from the directory that `FRONDE_SITE_ROOT` names. The interface needs
the message types and the request-card checks of `crates/protocol`, and it should need few
libraries of its own.

## Decision

- `crates/protocol` writes the TypeScript types with ts-rs, a dev-dependency, rather than specta:
  ts-rs reads serde's attributes, so it warns of the ones that change nothing in the types. The
  tests in `crates/protocol/src/interface.rs` fail when `interface/src/protocol/generated.ts` is
  stale, and `mise run interface-types` writes it again. The `without_null` post-processing in
  the same file drops the `null` of an optional field: serde leaves an absent field out, it never
  sends `null`.
- The port of `fronde_protocol::request::check` in `interface/src/protocol/check.ts` is tested
  against `vectors.json`, which the Rust tests write: the page and the server must agree on every
  vector.
- `interface/src/router.ts` follows the browser's history for the few addresses of the app. No
  routing library.
- The shadcn primitives are vendored as source in `interface/src/components/primitives`, with
  their licence beside them (`LICENSE-shadcn`, MIT).
- The node serves the interface that `FRONDE_SITE_ROOT` names. There is no flag for it. The
  default stays the Dioxus build that `mise run web-build` writes, until the React interface
  reaches parity.

## Consequences

Good: the types cannot drift from the server's, and the page says what is wrong with a card before
it sends it, with the same answers as the server.

Bad: two interfaces coexist until parity. The parity work, and then the removal of `crates/web` and
`crates/client`, come later. `npm audit` reports 4 moderate advisories, all in build-time packages
(workbox-build); `npm audit --omit=dev` reports none, so none reach a browser.
