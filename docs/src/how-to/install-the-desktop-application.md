# Install the desktop application on Linux

The desktop application is a node and its web interface in one program. It needs no terminal and
no service: it starts its node itself, with the confinement of the agents
([ADR 0026](../explanation/decisions/0026-desktop-application.md)). This guide covers Linux.
See [Release Fronde](release.md) for the other targets and their limitations.

## Requirements

- Linux with WebKitGTK 4.1, such as Debian 13 (trixie). Agent confinement requires Linux 6.2
  or newer.
- The programs of your agents, which the package does not hold: for Claude, the adapter
  `claude-agent-acp` (npm package `@agentclientprotocol/claude-agent-acp`), which needs
  Node.js. See [the other providers](connect-a-codex-account.md) for theirs.
- For an AppImage, FUSE 2 (`libfuse2t64` on Debian).

## Get a package

For x86-64 Linux, look for `fronde-desktop-v…-x86_64-unknown-linux-gnu` with the extension
`.deb`, `.AppImage` or `.rpm` in [GitHub Releases](https://github.com/AlixANNERAUD/fronde/releases)
or the Linux [CI artifact](release.md#test-a-build). **The RPM is experimental.** CI inspects
the package but does not test installation on Fedora. Check your download against its
[SHA-256 checksum](release.md#test-a-build), then skip to [Install](#install). Otherwise, build
from a checkout.

## Build the packages

1. Install the development packages:

   ```sh
   sudo apt install build-essential pkg-config curl wget file unzip patchelf \
     libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
   ```

2. Install the tools of the repository:

   ```sh
   mise install
   ```

3. Build:

   ```sh
   mise run desktop-build
   ```

The task builds the web interface, the components and the Python runtime, then the packages in
`deb/`, `appimage/` and `rpm/` under `target/release/bundle/`. The packages are not signed.
To make the AppImage, the Tauri command line downloads its AppImage tools on the first run.

## Install

Choose one format below. Replace `X.Y.Z` with the version in the filename.

### From a download

Run the command for your package from the directory that holds it. For the AppImage, move it
to where you want it to stay before running it.

```sh
sudo apt install ./fronde-desktop-vX.Y.Z-x86_64-unknown-linux-gnu.deb
```

```sh
sudo dnf install ./fronde-desktop-vX.Y.Z-x86_64-unknown-linux-gnu.rpm
```

```sh
chmod +x ./fronde-desktop-vX.Y.Z-x86_64-unknown-linux-gnu.AppImage
./fronde-desktop-vX.Y.Z-x86_64-unknown-linux-gnu.AppImage
```

### From a local build

From the checkout, use the corresponding file under `target/release/bundle/`. Here are the paths
for a local x86-64 build:

```sh
sudo apt install ./target/release/bundle/deb/Fronde_X.Y.Z_amd64.deb
```

```sh
sudo dnf install ./target/release/bundle/rpm/Fronde-X.Y.Z-1.x86_64.rpm
```

```sh
chmod +x ./target/release/bundle/appimage/Fronde_X.Y.Z_amd64.AppImage
./target/release/bundle/appimage/Fronde_X.Y.Z_amd64.AppImage
```

## First launch

Start **Fronde** from the applications menu, or run the AppImage. The first launch creates your
node:

| Path | Content |
| --- | --- |
| `~/.local/share/fronde-desktop/` | The configuration `fronde.toml`, its secrets, the master key and, in `webview/`, what the window stores |
| `~/.local/share/fronde/` | The data: memory, conversations and the agents' directories |

`XDG_DATA_HOME` replaces `~/.local/share` when it is set. The window opens on the chat, already
signed in.

Another browser or an MCP client on the same computer reaches the node on
`http://127.0.0.1:<port>`. The file `fronde-desktop/port` holds the port. The application keeps it
from one launch to the next while it is free. A browser signs in with the password in
`fronde_password`, an MCP client uses the token in `fronde_token`
([Connect an agent over MCP](connect-an-agent-over-mcp.md)).

Edit `fronde.toml` to change the node, as for `fronde serve` ([Configuration](../reference/configuration.md)),
then quit and start Fronde again. The application always listens on loopback, whatever
`[server] listen` says.

Then give your agent its token, as in [Sign Fronde in to Claude](sign-in-to-claude.md).

### The agent programs

The application looks for the agent programs on the `PATH` of your desktop session. This `PATH`
is often shorter than the one of your terminal. If a message says that a program was not found,
give its full path and the `PATH` of the programs it starts:

```toml
[agent]
command = ["/home/you/.local/bin/claude-agent-acp"]
env = { PATH = "/home/you/.local/bin:/usr/local/bin:/usr/bin:/bin" }
```

## Daily use

- Closing the window keeps the node running. Scheduled tasks and agents go on.
- The tray icon has **Ouvrir Fronde**, **Lancer à l'ouverture de session** and **Quitter**.
- **Lancer à l'ouverture de session** writes `~/.config/autostart/fronde.desktop`. The
  application then starts with its session, without a window.
- While the window is hidden, Fronde sends system notifications for new requests without
  showing the card text. Open Fronde to review and answer the requests.
- Starting Fronde again opens the window of the one that runs.
- If you sign out in the window, close it and open Fronde again to sign back in. The same applies
  after another browser changes the password on the [settings page](use-the-settings-page.md).
- A paired machine opens in the window from **Mes connexions**
  ([Pair two machines](pair-two-machines.md)).

### GNOME has no tray

GNOME removed tray icons, and calls this a design. Install the **AppIndicator and
KStatusNotifierItem Support** extension (`gnome-shell-extension-appindicator` on Debian) to see
the icon. Without it, start Fronde again to open the window, and stop it from a terminal:

```sh
fronde-desktop --quit    # or the AppImage's path, with --quit
```

## Connect your browser

The [browser extension](install-the-browser-extension.md) lives in your browser, not in the
application. In that browser, open `http://127.0.0.1:<port>/auth/browser` (the file
`fronde-desktop/port` holds the port), sign in with the password in `fronde_password`, open that
address again, and create a code. **Appairer ce navigateur** on a card of the window opens the
same page.

## Use the command line

The application binary also is the `fronde` command line: every argument other than `--hidden`
and `--quit` goes to it.

```sh
fronde-desktop check --config ~/.local/share/fronde-desktop/fronde.toml
```

To reach this computer from another one, link its node to a [central](set-up-a-central.md) or to
a node that [accepts links](pair-two-machines.md). Quit the application, then run `link` this
way. The application's own node listens on loopback only, so link out from it rather than to it:
a code that its page **Mes connexions** makes works only for a machine that reaches this one
through a reverse proxy on this computer.

## A node that already runs on this computer

The application uses the default data directory of a node. If you ran `fronde serve` with that
directory, the application opens the same memory and conversations. Stop the service first: two
nodes cannot share a data directory.

```sh
systemctl --user disable --now fronde
```

The application has its own configuration. If your old node kept its master key in a file, copy
that `master.key` to `~/.local/share/fronde-desktop/`, or the stored secrets stay closed.

## Troubleshooting

### The window is blank, which is minimalism taken too far

Some graphics drivers and WebKitGTK disagree. Start Fronde with
`WEBKIT_DISABLE_DMABUF_RENDERER=1`.

### Fronde says it could not start

The window shows the reason. Run `fronde-desktop` from a terminal to read the log.

### Fronde says that another user can change a directory

The application keeps its sign-in cookie in `~/.local/share/fronde-desktop`. It refuses to start
when another user can write a directory on the way to it, or owns it. Make the directory that
the message names yours and run `chmod go-w` on it. You can also set `XDG_DATA_HOME` to a
directory of your own.
