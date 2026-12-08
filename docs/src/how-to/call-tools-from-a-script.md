# Call tools from a script

Put the `fronde` executable on `PATH`. Set the hub URL and read the bearer token from
the private file that `server.token` names. The `fronde init` command writes this file as
`fronde_token` next to the configuration file. Use the path to that file in the command below.

```sh
export FRONDE_URL=http://127.0.0.1:8484
FRONDE_HUB_TOKEN="$(cat ./fronde_token)"
export FRONDE_HUB_TOKEN
```

List tools and inspect a tool's parameters before you call it.

```sh
fronde ls memory
fronde describe memory_search
fronde run memory_search --json '{"query":"train"}'
```

For Python 3.8 or later, write the bundled module beside your script or into a directory on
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
