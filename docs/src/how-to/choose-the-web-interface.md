# Choose the web interface

Fronde has two web interfaces while the React one replaces the Dioxus one
([decision 0007](../explanation/decisions/0007-react-pwa.md)). The node serves the files of one of
them, from the directory that `FRONDE_SITE_ROOT` names.

| Interface | Build | Files |
| --- | --- | --- |
| Dioxus (the default) | `mise run web-build` | `target/dx/fronde-web/release/web/public` |
| React | `mise run interface-build` | `interface/dist` |

## Serve the React interface

```sh
mise run interface-build
FRONDE_SITE_ROOT="$PWD/interface/dist" target/release/fronde serve --config fronde.toml
```

With `mise run dev`, set the same variable: `FRONDE_SITE_ROOT="$PWD/interface/dist" mise run dev`.
For a systemd service, set it in a drop-in file.

The container image holds the Dioxus interface only.

## Install it on a phone

The React interface is a progressive web app. A browser can add it to the home screen. Browsers
allow this, and the service worker, in a secure context only: https, `localhost`, `127.0.0.1` and
`[::1]` ([run behind a reverse proxy](reverse-proxy.md)).

The service worker keeps the files of the page, not the conversations: the chat needs the node.
This has two effects:

- After you build a new version, a browser shows the previous version once more, then the new one.
- A signed-out browser shows an empty chat for a moment before the sign-in page.

## Go back to the Dioxus interface

Set `FRONDE_SITE_ROOT` back. In each browser that opened the React interface, clear the data of
the site: its service worker keeps showing the React page otherwise.
