# Call tools from a script

Put the `fronde` executable on `PATH`. Set the hub URL and read the bearer token from
a private file. Replace `./fronde_token` with the path to your token file.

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
fronde __python-module > fronde.py
```

```python
import fronde

matches = fronde.search("find calendar events")
results = fronde.run("memory_search", query="train")
answer = fronde.ask("Which route suits you?", choices=["Direct", "Via Lyon"])
```

`fronde.ask` waits for a response in the chat and returns the status and answer fields.
`fronde.run` returns the decoded result or text. Catch `fronde.ToolError` to handle a
failed call. Set `FRONDE_BIN` to use an executable at a specific path. The Python module
uses the same hub URL and bearer token as the command line.

See the [command line reference](../reference/command-line.md#call-hub-tools).
