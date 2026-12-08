# Call tools from a script

## From a thread

Fronde sets `FRONDE_URL` to the node's loopback address and gives each process its thread's
`FRONDE_HUB_TOKEN`. Run `fronde` from the shell or `import fronde` in Python 3.8 or later.
Fronde puts the executable on `PATH` and the module on `PYTHONPATH`. Calls use the same
thread identity and tool permissions as calls from the conversation.

The container image has no native Python interpreter. Install Python 3.8 or later to use
`import fronde` inside the container.

## From outside a thread

Put the `fronde` executable on `PATH`. Set the hub URL and read the bearer token from
the private file that `server.token` names. The `fronde init` command writes this file as
`fronde_token` next to the configuration file. Use the path to that file in the command below.

```sh
export FRONDE_URL=http://127.0.0.1:8484
FRONDE_HUB_TOKEN="$(cat ./fronde_token)"
export FRONDE_HUB_TOKEN
```

## Call tools

List tools and inspect a tool's parameters before you call it.

```sh
fronde ls memory
fronde describe memory_search
fronde run memory_search --json '{"query":"train"}'
```

Outside a thread, write the bundled Python module beside your script or into a directory on
`PYTHONPATH`.

```sh
fronde python-module > fronde.py
```

```python
import fronde

matches = fronde.search("find calendar events")
results = fronde.run("memory_search", query="train")
answer = fronde.ask("Which route suits you?", choices=["Direct", "Via Lyon"])
```

The `ask` command waits for a response in the chat. The person can select **Autre…**
in the chat to type an answer. If you omit the choices, the card also shows two
buttons, **Answer in my own words** and **No answer**. Submitting either button by
itself prints `declined` in text mode or returns the status `no_answer` with `--json`.

In Python, `fronde.ask` returns the status and any answer fields. `fronde.run` returns
the decoded JSON value. Catch `fronde.ToolError` to handle a failed call. Set `FRONDE_BIN`
to use an executable at a specific path. The Python module uses the same hub URL and
bearer token as the command line.

See the [command line reference](../reference/command-line.md#call-hub-tools).
