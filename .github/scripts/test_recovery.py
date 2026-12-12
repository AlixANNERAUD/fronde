"""Cold restore with the built Linux CLIs. Disposable loopback only, no real accounts."""

import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import tempfile
import time
import unittest

BIN = Path(os.environ.get("FRONDE_TEST_BIN_DIR", "target/release")).resolve()
VALUE = "only-for-the-recovery-test"

NODE = """\
[server]
listen = "127.0.0.1:0"
token = { file = "token" }
[data]
dir = "data"
timezone = "Europe/Paris"
[secrets]
backend = "file"
"""

CENTRAL = """\
[server]
listen = "127.0.0.1:0"
[data]
dir = "data"
"""


class Recovery(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        root = Path(directory.name).resolve()
        self.source = root / "source"
        self.restored = root / "restored"
        self.snapshot = root / "snapshot"
        self.saved_key = root / "separate-key"
        for instance in (self.source, self.restored):
            instance.mkdir(mode=0o700)

    def cli(self, instance, program, *args, value="", error=None):
        config = "fronde.toml" if program == "fronde" else "central.toml"
        # Do not inherit credentials, a keychain connection or the runner's home.
        # Discard the one-time password from "person add" even on a failed test.
        adding_person = args[:2] == ("person", "add")
        result = subprocess.run(
            [BIN / program, *args, "--config", instance / config],
            cwd=instance,
            env={"HOME": str(instance), "FRONDE_KEYCHAIN": "off", "RUST_LOG": "error"},
            input=value,
            stdout=subprocess.DEVNULL if adding_person else subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=30,
        )
        output = (result.stdout or "") + result.stderr
        self.assertNotIn(VALUE, output)
        if error is None:
            self.assertEqual(result.returncode, 0, output)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, output)
        return result.stdout

    def configure_nodes(self, chat=False):
        for instance in (self.source, self.restored):
            settings = NODE
            if chat:
                # The adapter cannot exist in this empty private directory. The node
                # still records the message and attachment before the turn fails.
                adapter = json.dumps(str(instance / "absent-adapter"))
                settings += f'\n[web]\nauth = "none"\n[agent]\ncommand = [{adapter}]\n'
            (instance / "fronde.toml").write_text(settings)
            token = instance / "token"
            token.write_text(os.urandom(16).hex())
            token.chmod(0o600)

    def test_node_needs_the_key_from_the_same_snapshot(self):
        self.configure_nodes()
        self.cli(
            self.source,
            "fronde",
            "secret",
            "set",
            "example",
            "--origin",
            "https://fixture.invalid",
            value=VALUE,
        )
        data = self.source / "data"
        (data / "memory").mkdir(exist_ok=True)
        (data / "memory/USER.md").write_text("I like trains.\n")

        # Each CLI has exited. The copy must survive a later key rotation.
        shutil.copytree(data, self.snapshot, symlinks=True)
        self.assertFalse((self.snapshot / "master.key").exists())
        shutil.copy2(self.source / "master.key", self.saved_key)
        self.cli(self.source, "fronde", "secret", "rotate-key")

        restored = self.restored / "data"
        shutil.copytree(self.snapshot, restored, symlinks=True)
        self.assertTrue((restored / "fronde.db").is_file())
        key = self.restored / "master.key"
        # Rotation on the disposable restore must first open every sealed secret.
        rotate = ("fronde", "secret", "rotate-key")
        self.cli(self.restored, *rotate, error="is missing")
        self.assertFalse(key.exists())
        shutil.copy2(self.source / "master.key", key)
        self.cli(self.restored, *rotate, error="not the one that sealed")
        shutil.copy2(self.saved_key, key)
        rotated = self.cli(self.restored, *rotate)
        self.assertIn("1 stored secret(s) sealed again", rotated)
        entries = self.cli(self.restored, "fronde", "secret", "list")
        self.assertTrue(entries.startswith("example\thttps://fixture.invalid\t"), entries)
        self.assertEqual((restored / "memory/USER.md").read_text(), "I like trains.\n")

    def chat(self, instance, mode):
        client = Path(__file__).resolve().with_name("recovery_chat.mjs")
        node = shutil.which("node")
        self.assertIsNotNone(node, "Use the Node.js version pinned in mise.toml")
        # No inherited provider, adapter search path, proxy, keychain or Node options.
        env = {
            "HOME": str(instance),
            "TMPDIR": str(instance),
            "FRONDE_KEYCHAIN": "off",
            "RUST_LOG": "fronde::cli=info",
            "NO_COLOR": "1",
        }
        with tempfile.TemporaryFile() as log, subprocess.Popen(
            [BIN / "fronde", "serve", "--config", instance / "fronde.toml"],
            cwd=instance,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=log,
        ) as server:
            try:
                # Read the kernel-assigned port instead of racing another listener.
                deadline = time.monotonic() + 15
                while server.poll() is None and time.monotonic() < deadline:
                    output = os.pread(log.fileno(), 65536, 0)
                    address = re.search(rb"listening on (http://127\.0\.0\.1:[0-9]+) ", output)
                    if address:
                        break
                    time.sleep(0.05)
                else:
                    self.fail("No disposable node listening. Use the Linux release binaries.")
                result = subprocess.run(
                    [node, client, mode, address[1].decode("ascii")],
                    cwd=instance,
                    env=env,
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    check=True,
                    timeout=15,
                )
            finally:
                server.send_signal(signal.SIGINT)
                try:
                    server.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    server.kill()
                    raise
        self.assertEqual(server.returncode, 0)
        return json.loads(result.stdout)

    def test_node_replays_the_conversation_and_serves_the_attachment(self):
        self.configure_nodes(chat=True)
        original = self.chat(self.source, "seed")
        # chat() waits for the process to exit before any copy. Make stale absolute
        # paths fail: the restored node must not read the file from the original.
        data = self.source / "data"
        shutil.copytree(data, self.snapshot, symlinks=True)
        data.rename(self.source / "offline")
        shutil.copytree(self.snapshot, self.restored / "data", symlinks=True)
        self.assertTrue((self.restored / "data/fronde.db").is_file())
        self.assertEqual(self.chat(self.restored, "replay"), original)

    def test_central_restores_only_people_at_snapshot_time(self):
        for instance in (self.source, self.restored):
            (instance / "central.toml").write_text(CENTRAL)
        self.cli(self.source, "fronde-central", "person", "add", "before")
        shutil.copytree(self.source / "data", self.snapshot, symlinks=True)
        self.cli(self.source, "fronde-central", "person", "add", "after")

        restored = self.restored / "data"
        shutil.copytree(self.snapshot, restored, symlinks=True)
        self.assertTrue((restored / "central.db").is_file())
        people = self.cli(self.restored, "fronde-central", "person", "list")
        self.assertEqual(people.splitlines(), ["before"])


if __name__ == "__main__":
    unittest.main()
