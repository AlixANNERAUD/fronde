# 0026. Desktop application

Status: Accepted (2026-12-10)

## Context

A person wants to use Fronde on their own computer as an application. They do not want to open a
terminal, write a configuration or start a service. The node serves one person (ADR 0002), so
the computer that runs the application can run the node too.

## Decision

**Framework.** The desktop application uses Tauri 2. It shows the node's web interface in the
system web view, which is WebKitGTK on Linux. The interface stays one code base (ADR 0018).

**The node is always inside.** The application starts the node in its own process through the
`fronde` library: `fronde::start_node` and `Node::run_until`, which `fronde serve` also uses.
There is no second binary and no sidecar process. There is no client-only mode. Only the central
has no embedded node. A person reaches their other machines through node pairing
([ADR 0025](0025-node-pairing.md)).

**One binary, two roles.** Agents run `fronde` commands, and `fronde __confine` confines each
agent. The package has no separate `fronde` binary, so the application binary answers these
commands. At each launch the application makes a link `bin/fronde` to itself in its directory,
and agents find it on their `PATH`. The binary starts the application when it has no argument
other than `--hidden` and `--quit`. It gives any other argument to the `fronde` command line.

**Network.** The node listens on loopback only. It takes the port of the last launch when that
port is free, else any free port. A stable port keeps the address of the pages, and with it what
the web view stored for them.

**Sign-in.** The application does not ask for the web password. It runs the node, so it computes
the sign-in cookie and gives it to its own web view. The node keeps its sign-in for every other
client. We rejected `[web] auth = "none"`: any local user or process could then use the chat and
answer its cards.

The settings page can change the password, which changes the cookie. The window gets the new
cookie with the answer when the change comes from the window. When it comes from another browser,
the window goes to the sign-in page. It also goes there when the person signs out. The
application signs its window in again when it next shows it.

**The window.** The window shows the node's own pages and the pages of a paired machine, which
the node serves on `<id>.localhost` ([ADR 0025](0025-node-pairing.md)). Every other address opens
in the system's browser. So does the pairing of the browser extension: an extension cannot live
in the window.

**Web view storage.** WebKitGTK writes its cookies in a text file, with the permissions of the
user's umask, and the sign-in cookie lasts 30 days. The web view thus stores everything in
`fronde-desktop/webview`, in a directory that only its owner can open. The application refuses a
link in place of this directory, of `fronde-desktop` or of `fronde-desktop/bin`. A private
directory is not enough when another user can change a directory above it: that user could move
it aside and put a link to their own directory in its place. The application thus refuses to
start when a directory on the way, links followed, belongs to another user than root or the
owner, or when others can write it. A sticky directory such as `/tmp` is accepted, because
others cannot move what is not theirs there. The owner's primary group may write, because
Debian gives each user a group of their own and a umask of 002. It also closes
to others `fr.anneraud.fronde`, where Tauri puts the storage of a window that has none of its
own, as the window of a failed start does.

**First launch.** The application writes the configuration and its secrets as `fronde init` does.
They go in `fronde-desktop`, in the platform's data directory. The data goes in the default data
directory of a node, beside it. The master key file of the stored secrets is thus out of the
data directory, as for every node.

**What the application changes in memory.** It sets the listen address, turns off
`[web] secure_cookie` (the window uses plain HTTP on loopback), and sets `[python] dir` to the
Python runtime in its package when the configuration has none. From an AppImage, it also lets
agents read the mounted files, because the `fronde` command they run loads libraries from there.
It does not write these values: the path of an AppImage's files changes at each launch.

**Shipped components.** At each launch the application copies the components of its package to
`fronde-desktop/components`. A component entry that a card writes in the configuration then
stays valid after the next launch and after an update.

**Confinement.** Agents keep the Landlock and seccomp confinement on Linux.

**Desktop features.** The application has a tray icon with "Ouvrir Fronde" and "Quitter".
Closing the window keeps the node running. The tray menu can start the application at login with
an XDG autostart entry. A system notification says that a request card waits when the window is
hidden.

**Packages and build.** Linux only: a `.deb` package and an AppImage, without code signing.
The crate `crates/desktop` is a workspace member, but Tauri is behind its feature `app`. The
workspace commands then build and test the decisions of the application on a machine without
WebKitGTK. We rejected a crate that is out of the workspace: its tests would not run with the
others. `mise run desktop-build` and `mise run desktop-lint` turn the feature on.

## Not built

- Windows and macOS packages.
- Confinement on these systems: Seatbelt on macOS; WSL2 first, then AppContainer, on Windows.
- Code signing, macOS notarization and automatic updates.

## Consequences

Good:

- The application and `fronde serve` run the same node, from the same start path.
- A person installs one package and needs no terminal to start.

Bad:

- The package does not hold the agent programs. The session's `PATH` or `[agent]` must name
  them.
- The application and a `fronde serve` on the same data directory cannot run at the same time.
- A desktop without a tray (GNOME without an extension) shows no icon. The person starts the
  application again to open the window.
- The build of the application needs the development packages of WebKitGTK and GTK.
