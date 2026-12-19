"""Exercise the Compose page probe offline: python3 -B deploy/test/test_sign_in_readiness.py."""

from contextlib import nullcontext
from email.message import Message
import http.client
from pathlib import Path
import runpy
import socket
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch


PROBE = Path(__file__).resolve().parents[2] / ".github/scripts/check_sign_in.py"
NODE_PAGE = b"""<!doctype html>
<html><head>
<script type="module" src="/assets/index.js"></script>
<link rel="modulepreload" href="/assets/chunk.js">
<link rel="stylesheet" href="/assets/index.css">
</head><body><div id="main"></div></body></html>"""
CENTRAL_PAGE = b"""<!doctype html>
<form method="post" action="/central/sign-in">
<input name="name">
<input name="password" type="password">
</form>"""


def node_responses():
    return {
        "/sign-in": (200, "text/html; charset=utf-8", NODE_PAGE),
        "/assets/index.js": (200, "text/javascript", b"import './chunk.js';"),
        "/assets/chunk.js": (200, "application/javascript", b"export {};"),
        "/assets/index.css": (200, "text/css", b"main { display: block; }"),
    }


class Readiness(unittest.TestCase):
    def run_probe(self, role, expected_port, responses):
        paths = []

        def connect(host, port, **_):
            self.assertEqual((host, port), ("127.0.0.1", expected_port))
            selected = None

            def request(method, path):
                nonlocal selected
                self.assertEqual(method, "GET")
                self.assertIn(path, responses)
                paths.append(path)
                selected = responses[path]

            def getresponse():
                status, mime, body = selected
                headers = Message()
                headers["Content-Type"] = mime
                return nullcontext(SimpleNamespace(status=status, headers=headers, read=lambda: body))

            return SimpleNamespace(request=request, getresponse=getresponse, close=lambda: None)

        with (
            patch.object(sys, "argv", [str(PROBE), role]),
            patch.object(socket, "socket", side_effect=AssertionError("offline fixture opened a socket")),
            patch.object(http.client, "HTTPConnection", side_effect=connect),
        ):
            runpy.run_path(str(PROBE), run_name="__main__")
        return paths

    def test_node_checks_the_shell_and_all_packaged_assets(self):
        responses = node_responses()
        self.assertCountEqual(self.run_probe("node", 8484, responses), responses.keys())

    def test_sign_in_html_does_not_hide_a_missing_preloaded_chunk(self):
        responses = node_responses()
        responses["/assets/chunk.js"] = (404, "text/plain", b"Not found")
        with self.assertRaisesRegex(SystemExit, r"/assets/chunk\.js: HTTP 404"):
            self.run_probe("node", 8484, responses)

    def test_ok_html_fallback_is_not_a_javascript_bundle(self):
        for mime, message in [
            ("text/html", "unexpected content type text/html"),
            ("application/javascript", r"markup instead of \.js"),
        ]:
            with self.subTest(mime=mime):
                responses = node_responses()
                responses["/assets/index.js"] = (200, mime, NODE_PAGE)
                with self.assertRaisesRegex(SystemExit, rf"/assets/index\.js: {message}"):
                    self.run_probe("node", 8484, responses)

    def test_central_checks_its_own_form_without_node_assets(self):
        responses = {"/central/sign-in": (200, "text/html", CENTRAL_PAGE)}
        self.assertEqual(self.run_probe("central", 8485, responses), ["/central/sign-in"])


if __name__ == "__main__":
    unittest.main()
