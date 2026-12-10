# Fronde browser extension

A WebExtension (Manifest V3) that connects your browser to your own Fronde node. It runs in
Chrome and Edge (116 or later), Firefox (140 or later) and Zen.

The node uses it to reach a site as you: with your cookies, from your computer, on the sites that
you allow. [PROTOCOL.md](PROTOCOL.md) defines the messages between the node and the extension.

The node and extension must support protocol version 3. Pair the extension at `/auth/browser`
on the node. For checks by hand, use `npm run stand-in-node` (see
[Browser extension](../docs/src/reference/browser-extension.md)).

This is a standalone project. It shares no code with the Rust crates.

## Build and test

From the root of the repository:

```sh
mise run extension-build   # dist/chromium and dist/firefox
mise run extension-test    # type check, unit tests, end-to-end test
npm run --prefix extension zip   # the store packages and the sources archive, in dist/
```

The end-to-end test loads the built extension in headless Chromium with a new profile under
`dist/`. It uses `/usr/bin/chromium`, or the program named by `FRONDE_CHROMIUM`. It is skipped
when there is no Chromium. Firefox has no automated test: Playwright cannot load extensions in it.
The repository has no continuous integration workflow, so run `mise run extension-test` by hand
before you push a change to the extension.

Chromium refuses a long `TMPDIR` ("Socket path too long").

## Load it without a store

### Chrome

1. Open `chrome://extensions`.
2. Turn on **Developer mode**.
3. Select **Load unpacked** and choose `extension/dist/chromium`.

### Edge

1. Open `edge://extensions`.
2. Turn on **Developer mode**.
3. Select **Load unpacked** and choose `extension/dist/chromium`.

### Firefox and Zen

1. Open `about:debugging#/runtime/this-firefox`.
2. Select **Load Temporary Add-on** and choose `extension/dist/firefox/manifest.json`.

The browser removes a temporary add-on when it closes. A permanent installation needs a signed
package: see [Publish the browser extension](../docs/src/how-to/publish-the-browser-extension.md).

## Source layout

| Path | Role |
| --- | --- |
| `src/entrypoints/` | The files that WXT builds: the background script, the popup and the injected scripts |
| `src/entrypoints/background.ts` | Wires the parts to the browser |
| `src/connection.ts`, `src/protocol.ts` | The WebSocket to the node: pairing, reconnection, messages |
| `src/requests.ts`, `src/approvals.ts` | Carries out a request; the requests that wait for the person |
| `src/gate.ts` | The origins that the person allowed |
| `src/runner.ts`, `src/force_headers.ts`, `src/redirects.ts` | The gateway `fetch`, kept on the allowed origins |
| `src/pages.ts`, `src/tabs.ts`, `src/entrypoints/page.ts` | Page driving, in the tabs that the extension owns |
| `src/given_tabs.ts` | The tab that the person gives |
| `src/marks.ts`, `src/signals.ts`, `src/entrypoints/indicator.ts` | The state of each tab: the pill, the badge and the pause |
| `src/records.ts`, `src/recorder.ts`, `src/entrypoints/wrapper.ts`, `src/entrypoints/relay.ts` | The network record |
| `src/placeholders.ts` | Replaces secrets, and puts them back for the same origin |
| `src/hand_over.ts` | Reads the pairing code on the node's page |
| `src/entrypoints/popup/` | The popup, in French like the rest of the interface |
| `wxt.config.ts` | The two manifests and the [WXT](https://wxt.dev) build |
| `public/icons/` | The icons |
| `stand_in_node.ts` | A stand-in for the node, for checks by hand |
