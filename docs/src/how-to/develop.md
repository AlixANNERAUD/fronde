# Develop and contribute

Everything goes through [mise](https://mise.jdx.dev), which pins the toolchain and routes Cargo
through mr-boxington. `AGENTS.md` at the root of the repository has the layout of the crates and
the rules the code follows.

## Set up

```sh
mise install
mise run agent   # the Claude adapter, to chat with a real agent
```

## Tasks

| Command | Does |
| --- | --- |
| `mise run format` | Formats the code, the component SDK and components included |
| `mise run lint` | rustfmt check and clippy with `-D warnings`, on the Rust workspace, component SDK and components |
| `mise run components` | Builds each Wasm component project into `components/dist` |
| `mise run python` | Fetches the pinned CPython WASI build into `python/` (see below) |
| `mise run test` | The test suite (nextest), after `components` and `python` |
| `mise run deny` | cargo-deny: advisories, licences, bans, sources, for the server, the component SDK and each component |
| `mise run check` | What CI runs: lint, tests, cargo-deny, `interface-test` |
| `mise run cross-check` | Checks the server packages for Windows GNU and Apple Silicon macOS from Linux |
| `mise run dev` | The server on <http://127.0.0.1:8484>, password `fronde` |
| `mise run interface-dev` | The web interface with hot reload on <http://127.0.0.1:5173> |
| `mise run interface-build` | Release build of the web interface into `interface/dist` |
| `mise run interface-test` | Type check and tests of the web interface |
| `mise run interface-types` | Writes the web interface's types and test vectors from `crates/protocol` |
| `mise run build` | Release build: `interface-build`, `components` and `python`, then `target/release/fronde`, which approves the components of `components/dist` it was built with |
| `mise run docs` | Builds this guide into `docs/book` |
| `mise run desktop-build` | The [desktop application](install-the-desktop-application.md)'s `.deb`, AppImage and `.rpm` into `target/release/bundle`, after `interface-build`, `components` and `python` |
| `mise run desktop-lint` | clippy on the desktop application with its window. `lint` checks it without, so this one needs WebKitGTK |
| `mise run extension-build` | Builds the [browser extension](install-the-browser-extension.md) into `extension/dist` |
| `mise run extension-test` | Type check and tests of the browser extension. `test` and `check` leave it out, and no continuous integration job runs it: run it by hand after a change in `extension/` |
| `mise run entities` | Regenerates the database entities (`crates/entity`) from the migrations |

Builds are heavy: run one Cargo command at a time, through a task or `mise exec -- cargo …`.

For the native build matrix, archives and Release-plz workflow, see [Release Fronde](release.md).

## Check the chat on a short screen

Use a browser for this check: the interface's unit tests do not lay out the page.

1. In a test node, open a long conversation with a long title and a pending request.
2. At 320 by 640 CSS pixels, type five lines without sending. Keep the message box focused
   and shrink the page to 340 pixels high. The conversation, pending count and full *Send*
   button must stay visible. Scroll the draft, then restore the height. Check the text,
   selection and focus.
3. Repeat with a turn running (*Stop*), then on a paired machine. Use the pending shortcut
   to focus the request. Check that the draft stays and the request is still open.
4. With a request in the current conversation, tab to each decision without activating it.
   Resize from 340 to 640 pixels high and back, then from 512 to 513. The whole focused
   button must stay visible. Repeat on a paired machine with a long name, several requests,
   the usage meter and 20-pixel insets. Open the thread menu and check that its last
   action can scroll into view above the bottom inset.
5. Repeat the height changes with a request's text field focused, then with the caret at
   the end of a six-line note on a choice. The focused field and caret must remain visible.
   Check that the note scrolls, the draft stays and the request is still open.

## Work on the desktop application

The crate `crates/desktop` builds in two ways. Without a feature it is only the decisions that
need no window (first launch, autostart, notification texts), which `lint` and `test` cover on
any machine. The feature `app` adds Tauri, the window and the binary, and needs the
[development packages](install-the-desktop-application.md#build-the-packages). Run
`mise run desktop-lint` after a change there. The package list of `mise run deny` includes the
feature. For a window without a package, run:

```sh
mise run interface-build
mise exec -- cargo run --package fronde-desktop --features app
```

This starts a real node on your own data: set `XDG_DATA_HOME` to a scratch directory to keep
away from it.

## Check other platforms from Linux

The task installs Zig and cargo-zigbuild for itself, so `mise install` does not fetch them. It
adds the two Rust targets, then checks the server packages for x86-64 Windows GNU and Apple
Silicon macOS.

```sh
mise run cross-check
```

Zig compiles the C dependencies for each target. It carries the C headers of both systems: clang
alone would need the macOS SDK, which Apple allows only on its own hardware. Cargo checks the Rust code without linking the
server, so the check finds compile errors only: linking and running on these platforms need a
native machine. The task excludes the web interface.

The compiler cache creates a Unix socket under `TMPDIR`. If the check fails with `path must be
shorter than SUN_LEN`, set `TMPDIR` to a shorter directory.

## Work on the web interface

The interface is a React and TypeScript app in `interface/`, with its own `package.json` and lock
file. Node.js comes from mise. Run the backend and the interface in two terminals:

```sh
mise run dev             # the server on 127.0.0.1:8484, password `fronde`
mise run interface-dev   # the interface with hot reload on 127.0.0.1:5173
```

Open <http://127.0.0.1:5173>. Vite serves the pages and passes the chat's WebSocket (`/ws`) and
the sign-in forms (`/auth/…`) to the server, so any route only the backend answers must stay under
one of those. The service worker runs only in the release build. `mise run dev` writes its
configuration, a random token and its data under `target/dev`, and needs the Claude adapter on the
`PATH` to chat.

For the agent to answer, sign it in once: run `claude setup-token` in your own terminal, then keep
the token where `mise run dev` looks for it, readable by you alone:

```sh
(umask 077; cat > target/dev/claude-token)   # paste the token, press Enter, then Ctrl-D
```

The TypeScript types of the messages come from `crates/protocol`. After a change there, run
`mise run interface-types` and commit the files it writes in `interface/src/protocol/`. A test of
`fronde-protocol` fails when they are stale. The page checks an answer with a TypeScript port of
the server's rules (`interface/src/protocol/check.ts`), tested against vectors that the same task
writes. The server stays the authority.

## The Python runtime

`code_run_python` runs CPython built for WASI (`wasm32-wasip1`). python.org publishes no WASI
build, so Fronde uses the one CPython's WASI maintainer builds from each release tag with
CPython's own `Platforms/WASI` script, at
[brettcannon/cpython-wasi-build](https://github.com/brettcannon/cpython-wasi-build).
`mise run python` downloads it over https into `python/` (git-ignored), with the
[tzdata](https://pypi.org/project/tzdata/) wheel for time zones, which the build lacks. It checks
both archives and `python.wasm` against hashes pinned in `mise.toml`, then byte-compiles the
standard library with the wasmtime CLI, so that runs do not compile the modules they import. It
does nothing when the same recipe, archives and `python.wasm` are already installed (a stamp,
`python/.installed`, records them). A lock, `python.lock`, keeps two runs from replacing
`python/` at once. The tests of `fronde-wasm` load the
runtime from `python/`, or from `FRONDE_PYTHON_DIR`.

To upgrade Python or tzdata:

1. Read the CPython changelog for WASI changes, and check that the new build still targets the
   WASI version the host links (`wasm32-wasip1` up to 3.15; 3.16 moves to WASI 0.3 components,
   which needs a component linker).
2. In the `python` task of `mise.toml`, change the URLs and the archives' sha256 (the GitHub
   release lists them, as does PyPI's JSON for the wheel), and the version in the path
   `lib/python3.15` if it changes.
3. Run `mise run python`. It stops at the check of `python.wasm`: put the new hash in both
   `mise.toml` and `PYTHON_WASM_SHA256` in `crates/wasm/src/python.rs`, which Fronde checks
   before it compiles the module.
4. Run `mise run test`.

## Change the database schema

The database is SQLite through [SeaORM](https://www.sea-ql.org/SeaORM/). A schema change is a new
migration in `crates/migration`, named `mYYYYMMDD_NNNNNN_purpose` and appended to
`Migrator::migrations`; a migration that was pushed is never edited, since databases that applied
it would never see the change. Then run `mise run entities`, which applies the migrations to a
throwaway database under `target/` and regenerates `crates/entity` with `sea-orm-cli`. The
entities are generated, never edited by hand. Fronde applies pending migrations at each start,
all in one transaction. sea-orm-migration runs a SQLite migration outside any transaction unless
it asks for one, so a migration of several statements also returns `Some(true)` from
`use_transaction`: it then applies whole or not at all wherever it runs.

## Tests

CI runs every selected root workspace test even after a failure, and still fails the check if
any test fails. To do the same locally, run `FRONDE_TEST_ALL=1 mise run test`.

Tests never touch a real calendar, model or MCP server: they use `wiremock`, in-process fakes and
temporary directories. One test does talk to the real Claude adapter on your subscription. It is
ignored by default and runs only by hand:

```sh
mise run agent
FRONDE_LIVE_AGENT=$PWD/agent/node_modules/.bin/claude-agent-acp \
  mise exec -- cargo nextest run -p fronde --test live --run-ignored only --no-capture
```

The path must be absolute: tests run from their crate's directory. `FRONDE_LIVE_CLAUDE` optionally
names the Claude Code to run instead of the adapter's own.

The confinement tests (`crates/server/tests/confine.rs`) run the agent through the real sandbox.
On a kernel that cannot confine it (no Landlock, ABI 1 or 2, or no seccomp), they check that the
agent refuses to start instead. On a CI runner whose kernel has Landlock, set
`FRONDE_REQUIRE_LANDLOCK=1`: they then fail rather than fall back to that check, so a runner that
lost Landlock does not pass silently. `real_adapter_starts_confined`, in the same file, runs the
real adapter under the sandbox; it is ignored, and runs with `FRONDE_LIVE_AGENT` set as above and
`--test confine`.

Tests and development runs never reach your keychain either: `mise.toml` and
`.cargo/config.toml` set `FRONDE_KEYCHAIN=off`, which makes Fronde act as if the machine had none,
so a master key made by a test or by `mise run dev` goes to a file. The Cargo setting covers a
bare `cargo test` too, from an IDE's test button for instance. `fronde serve` and `fronde secret
set` warn when it is set, and a keychain error names it. Tests of the keychain backend use the
fake keychain (`fronde-db`'s `testing` feature), never the real one.

## Documentation

This guide lives in `docs/src` and follows Diátaxis. A change to settings, endpoints, tools or
behaviour updates the matching pages in the same commit. Build it with `mise run docs` and open
`docs/book/index.html`.

## Commits

Work on `main`. Commits follow Conventional Commits (`feat:`, `fix:`, `docs:`…), in English and
the imperative mood.
