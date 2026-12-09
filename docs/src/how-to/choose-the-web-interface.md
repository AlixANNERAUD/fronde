# Choose the web interface

The node serves the React interface in `interface/`
([decision 0018](../explanation/decisions/0018-react-interface.md)). The earlier Dioxus interface
stays in the repository until its removal. The node serves the files in the directory that
`FRONDE_SITE_ROOT` names.

| Interface | Build | Files |
| --- | --- | --- |
| React (the default) | `mise run interface-build` | `interface/dist` |
| Dioxus (to be removed) | `mise run web-build` | `target/dx/fronde-web/release/web/public` |

`mise run build` and the container image build the React interface.

## Upgrade from an earlier Dioxus setup

If you set `FRONDE_SITE_ROOT` to `target/dx/fronde-web/release/web/public`, the node keeps serving
the Dioxus interface after an upgrade. Remove `FRONDE_SITE_ROOT` to serve `interface/dist` from
the working directory, or point `FRONDE_SITE_ROOT` to `interface/dist`.

## Go back to the Dioxus interface

The Dioxus interface has no [simple mode](use-simple-mode.md).

```sh
mise run web-build
FRONDE_SITE_ROOT="$PWD/target/dx/fronde-web/release/web/public" target/release/fronde serve --config fronde.toml
```

In each browser that opened the React interface, clear the data of the site. Its service worker
shows the React page otherwise.

## Install it on a phone

The React interface is a progressive web app. A browser can add it to the home screen. Browsers
allow this, and the service worker, in a secure context only: https, `localhost`, `127.0.0.1` and
`[::1]` ([run behind a reverse proxy](reverse-proxy.md)).

The service worker keeps the files of the page, not the conversations: the chat needs the node.
This has two effects:

- After you build a new version, a browser shows the previous version once more, then the new one.
- A signed-out browser shows an empty chat for a moment before the sign-in page.
