# 0018. The React interface

Status: Accepted (2026-12-08)

Implementation update (2026-12-09). The project removed the Dioxus interface. If an existing
deployment points `FRONDE_SITE_ROOT` to the old build, set it to the React build directory.

## Context

Decision 0007 makes the web interface a React and TypeScript progressive web app in `interface/`.
The node serves one built interface, from the directory that `FRONDE_SITE_ROOT` names. The interface needs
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
- The node serves `interface/dist` by default. `FRONDE_SITE_ROOT` selects another build.
- `mise run build` and the container image build the React interface. The build writes Brotli
  and gzip copies of its text files so the node can serve them directly.
- The framework-free model stays in `interface/src/model/`.
- The simple mode is a setting of the node, `[web] mode`. One node serves one person, so the
  setting is per person. The node sends it in each hello. The page hides parts of itself. The
  node changes nothing else.
- Before the first hello, the page shows the controls of neither mode.
- In the simple mode, a thread other than the home thread opens only to answer its cards.
- The owner browses each thread's working folder in the interface. The agent publishes nothing: it
  writes files there and names their path. This replaces the reports that threads published and
  their **Documents** page.
- The node resolves the paths of the folder with `cap-std` and serves them under `/ws/files`.
- On a wide screen the page has three columns: the conversation list, the conversation, and a side
  panel with tabs. The files are its first tab. A new viewer adds a tab. The panel has no docking
  and no tab drag. On a narrow screen it covers the page.
- CodeMirror 6 shows text and code, read only. It loads only when a file needs it, and each
  language loads apart. Editing can use the same component. No editor server runs on the node.
- `papaparse` reads CSV files for the table view.
- **Mes connexions** reads the names and origins of configured services. The web endpoint uses
  the same list as `services_list` and requires the chat sign-in. Browser pairing status is
  outside this list.

## Consequences

Good: the types cannot drift from the server's, and the page says what is wrong with a card before
it sends it, with the same answers as the server.

Until a review confirms parity, fixes to existing behaviour apply to both interfaces. Clear
the site data to remove the React service worker before switching back to Dioxus.

After the parity review, remove Dioxus in this order.

1. Delete `crates/web` and `crates/client`. Remove their Cargo workspace entries and unused
   Dioxus dependencies. Update `Cargo.lock`.
2. Remove `web-build`, `web-dev` and `web-css` from `mise.toml`. Remove their lint and test
   calls, the Dioxus CLI, the Tailwind CLI, and `DX_TELEMETRY_ENABLED`. Use the full Rust
   workspace in the lint and test tasks.
3. Remove the `wasm32-unknown-unknown` target from `mise.toml` and `mise.ci.toml`. Keep
   `wasm32-wasip2` for the components. Remove the generated Dioxus stylesheet entry from
   `.gitignore`.
4. Remove the Dioxus instructions from `AGENTS.md` and the user guide. Keep
   `FRONDE_SITE_ROOT` for deployments that serve the React build from another directory.
5. Run `mise run check` and `mise run build`. Verify that the container serves the React
   interface from `/app/site`.

`npm audit` reports 4 moderate advisories, all in build-time packages
(workbox-build); `npm audit --omit=dev` reports none, so none reach a browser.
