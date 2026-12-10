# See what the agent did

In the developer mode, the chat keeps what the agent did during each turn under one line. The
simple mode does not show it (see [Use the simple mode](use-simple-mode.md)).

## Open a turn's steps

While a turn runs, its steps show under **Travaille depuis 12 s**. When it ends, they close under
**A travaillé 17 s**. Select the line to open or close it. The duration counts from the message,
or the sub-agent's result, that started the turn to the turn's end.

The steps are, in order:

| Step | Shows | Opens to |
| --- | --- | --- |
| A command | The first line of the command, and **(échec)** or **(interrompu)** | The full command, its exit status and an excerpt of its output |
| Two commands or more in a row | **2 commandes lancées**, with the number that failed | The commands |
| A file change | **Modification**, **Suppression** or **Déplacement** with the file names | The full paths |
| Another tool call | Its title and status | Its files, when it names some |
| The model's thinking | **Réflexion** | The text |

What the agent said between two steps is with the steps. Its answer after the last step, request
cards and notices stay outside.

## Get the model's thinking

Fronde shows thinking only when the agent sends it. The Claude adapter sends none by default with
recent models. To ask for a summary, set this variable, then restart the node:

```toml
[agent]
env = { CLAUDE_CODE_THINKING_DISPLAY = "summarized" }
```

Fronde never sends the thinking back to an agent, and `threads_read` leaves it out.

## Limits

The log keeps the following. It cuts what is longer and says so in its place.

| Text | Cap |
| --- | --- |
| A tool call's title | 300 characters |
| A command | 4000 characters, 1900 a line |
| A command's output | 4000 characters, 500 a line: its first and last lines |
| The files of a tool call | 20 files |
| The thinking of a turn | 16000 characters |

- Fronde keeps the output of commands only, not of other tools.
- An agent that gives no exit status or no output gets none in the log.
- A turn from before this version shows its tool calls with their title and status only.
- A command or its output can contain a secret. See
  [What the log keeps of a turn](../explanation/security.md#what-the-log-keeps-of-a-turn).
