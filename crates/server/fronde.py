"""Call Fronde tools with the fronde executable."""

import json
import os
import subprocess


class ToolError(RuntimeError):
    """Fronde could not call a tool."""


def _call(*command, arguments=None):
    executable = os.environ.get("FRONDE_BIN", "fronde")
    try:
        input_text = json.dumps(arguments) if arguments is not None else ""
    except (TypeError, ValueError) as error:
        raise ToolError(f"arguments must be JSON values: {error}") from error
    try:
        completed = subprocess.run(
            [executable, *command],
            input=input_text,
            capture_output=True,
            encoding="utf-8",
        )
    except OSError as error:
        raise ToolError(f"Cannot start {executable!r}. Check FRONDE_BIN or PATH.") from error
    if completed.returncode:
        message = completed.stderr.strip()
        if message.startswith("error: "):
            message = message[len("error: "):]
        raise ToolError(message or f"fronde exited with status {completed.returncode}")
    try:
        return json.loads(completed.stdout)
    except json.JSONDecodeError as error:
        raise ToolError(f"fronde returned invalid JSON: {error}") from error


def run(tool, /, **arguments):
    """Call a tool and return its result."""
    return _call("run", "--json", "-", "--json-output", "--", tool, arguments=arguments)


def search(need, limit=5):
    """Find tools that match a need."""
    return _call("search", "--json", "--limit", str(limit), "--", need)


def ask(question, choices=None):
    """Ask one question and return the answer and its status."""
    options = [f"--choice={choice}" for choice in choices or ()]
    return _call("ask", "--json", *options, "--", question)
