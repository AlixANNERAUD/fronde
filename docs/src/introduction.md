# Introduction

Fronde is a personal assistant you host yourself. A **node** runs the agent and keeps the
conversations for one person.

## Start here

**Already have a Fronde address?**
[Sign in and try a first task](how-to/sign-in-to-the-chat.md#open-an-existing-node).
On a phone, open the HTTPS address in your browser. You don't need an app or a pairing code.
On your phone, `localhost` points to the phone itself, not the computer running your node.
Keep that computer online.

If you're setting up Fronde:

- **On one computer**, [install the Linux desktop app](how-to/install-the-desktop-application.md).
  Its node listens only on that computer.
- **On a phone**, use Fronde Central's HTTPS address if your node is already linked to it.
  For direct access without Central, run a server node, for example
  [with Docker Compose](how-to/run-in-docker.md#docker-compose), behind
  [an HTTPS reverse proxy](how-to/reverse-proxy.md).
- **To open your laptop's node from your desktop**, [pair your two nodes](how-to/pair-two-machines.md)
  without a central. Sign in on the desktop itself at its `localhost` address. Pair only if
  you trust the desktop to act as you on the laptop.
- **For a household**, give each person their own node. For one shared sign-in page,
  [set up Fronde Central](how-to/set-up-a-central.md) with a separate account for each person.
  [Give each node its own address](how-to/set-up-a-central.md#give-each-node-its-own-origin).
  Central connects people to their nodes. It does not run agents or store conversations.

Prefer one conversation without the thread list? Ask whoever runs your node to
[turn on simple mode](how-to/use-simple-mode.md).

## What it does

- **Chat** from a phone or a computer, behind a password. Answers stream in, the tools Fronde uses
  show as they run, any turn can be stopped, and the conversation survives restarts.
- **Remembers** what you tell it in plain Markdown files (`USER.md`, `MEMORY.md` and a dated
  journal), searchable and versioned with git.
- **Reads and writes your calendar and reminders** on any CalDAV server.
- **Brings in more tools** from upstream MCP servers, found on demand with `search_tools`.
- **Serves all of this over MCP** at `/mcp`, behind a bearer token, for your other agents.
- **Runs as one binary or one container**, configured with one TOML file. Secrets live in files
  or environment variables, never in the configuration.

For example, Fronde drives Claude Code through its
[ACP adapter](https://github.com/agentclientprotocol/claude-agent-acp) with your Claude
subscription. See [how other providers work](explanation/subscriptions.md#other-providers).

You can [choose French or English](how-to/use-the-settings-page.md#interface-language).
Some messages are still in French.

## How this guide is organised

The guide follows [Diátaxis](https://diataxis.fr):

- [Tutorials](tutorials/first-chat.md) take you from nothing to a first chat.
- [How-to guides](how-to/run-in-docker.md) answer one task each: Docker, signing in to Claude,
  connecting agents, adding MCP servers, the calendar, a reverse proxy, development.
- [Reference](reference/configuration.md) lists every setting, command, endpoint and tool.
- [Explanation](explanation/architecture.md) says how Fronde works and why it is built this way.

Pages say **planned** for what is designed but not built yet.

## The name

A *fronde* is a sling, the small one's weapon against giants, and *la Fronde* was the
17th-century French revolt against central power. Fronde runs at home and drives the big models
through your own subscriptions instead of locking you into their platforms. It is pronounced the
French way, /fʁɔ̃d/.
