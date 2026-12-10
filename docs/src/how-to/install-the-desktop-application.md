# Install the desktop application on Linux

The desktop application is a node and its web interface in one program. It needs no terminal and
no service: it starts its node itself, with the confinement of the agents
([ADR 0026](../explanation/decisions/0026-desktop-application.md)). Linux is the only system
with a package today, so Windows users keep the browser tab they already have too many of.

## Requirements

- Linux with WebKitGTK 4.1, such as Debian 13 (trixie). Landlock, in the kernel since 5.13,
  confines the agents.
- The programs of your agents, which the package does not hold: for Claude, the adapter
  `claude-agent-acp` (npm package `@agentclientprotocol/claude-agent-acp`), which needs
  Node.js. See [the other providers](connect-a-codex-account.md) for theirs.
- For an AppImage, FUSE 2 (`libfuse2t64` on Debian).

## Build the packages

No package is published yet, so build them from a checkout of the repository.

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
`target/release/bundle/deb/` and `target/release/bundle/appimage/`. The packages are not signed.
To make the AppImage, the Tauri command line downloads its AppImage tools on the first run.

## Install

With the Debian package:

```sh
sudo apt install ./target/release/bundle/deb/Fronde_*.deb
```

With the AppImage, put the file where it will stay, then make it executable:

```sh
chmod +x Fronde_*.AppImage
./Fronde_*.AppImage
```

## First launch

Start **Fronde** from the applications menu, or run the AppImage. The first launch creates your
node:

| Path | Content |
| --- | --- |
| `~/.local/share/fronde-desktop/` | The configuration `fronde.toml`, its secrets and the master key |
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
- When a request card waits and the window is hidden, a system notification says so.
- Starting Fronde again opens the window of the one that runs.
- If you sign out in the window, quit and start Fronde again to sign back in.

### GNOME has no tray

GNOME removed tray icons, and calls this a design. Install the **AppIndicator and
KStatusNotifierItem Support** extension (`gnome-shell-extension-appindicator` on Debian) to see
the icon. Without it, start Fronde again to open the window, and stop it from a terminal:

```sh
fronde-desktop --quit    # or the AppImage's path, with --quit
```

## Use the command line

The application binary also is the `fronde` command line: every argument other than `--hidden`
and `--quit` goes to it.

```sh
fronde-desktop check --config ~/.local/share/fronde-desktop/fronde.toml
```

To reach this computer from another one, link the node to a
[central](set-up-a-central.md): quit the application, then run `link` this way.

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
