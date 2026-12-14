# Use the simple mode

The simple mode is for a person who does not develop software. It shows one conversation and its
cards. It hides parts of the web interface and changes nothing in what Fronde or its agents do.

## Turn it on

Set the mode in the configuration of that person's node, then restart it:

```toml
[web]
password = { file = "/run/secrets/fronde_password" }
mode = "simple"
```

The person configures nothing. Set `mode = "developer"`, the default, to go back.

## What the person sees

| Shows | Does not show |
| --- | --- |
| The home thread, as one conversation | The thread list and the button for a new conversation |
| Messages and answers formatted as in developer mode, plus "Fronde is working…" ("Fronde travaille…" in French) during a turn | [What the agent did](see-what-the-agent-did.md): commands, other tool calls and thinking |
| Request cards, the tray and the count in the tab title | Lines about sub-agents |
| **Fichiers**, the [files of the conversation](browse-thread-files.md), and the paths in messages that open them | Developer controls for the thread |
| **Mes connexions**: service origins, paired browsers, machines and subscription accounts | Service setup controls |
| [**Réglages**](use-the-settings-page.md): language, scheduled tasks and node administration | A switch to override the node's mode |
| The connection state and the sign-out button | The subscription meter and the thread menu |

The addresses `/threads` and `/new` lead to the conversation after the node confirms the mode.
When you ask for a new conversation from a [paired machine](pair-two-machines.md), you must
choose whether to open the existing conversation instead.

A card of another thread, such as a sub-agent's, shows in the tray under **Ailleurs**. The link
opens that thread to answer the card. The thread has no message box and a link back to the
conversation.

## Limits

- Under **Mes connexions**, **Services** lists only gateway services (`/auth/services`). Components and upstream MCP
  sources are not listed.
- A sub-agent that runs while the home thread is idle shows no activity in the home conversation.
- A thread opened from **Ailleurs** has no stop button.
