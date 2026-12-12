"""Cold restore with the built Linux CLIs. No running servers, network or real accounts."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

BIN = Path(os.environ.get("FRONDE_TEST_BIN_DIR", "target/release")).resolve()
VALUE = "only-for-the-recovery-test"

NODE = """\
[server]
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

    def test_node_needs_the_key_from_the_same_snapshot(self):
        for instance in (self.source, self.restored):
            (instance / "fronde.toml").write_text(NODE)
            token = instance / "token"
            token.write_text("0123456789abcdef0123456789abcdef")
            token.chmod(0o600)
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
