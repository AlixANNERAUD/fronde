"""Check the default Compose sign-in pages from the host, without credentials."""

from contextlib import closing
from html.parser import HTMLParser
from http.client import HTTPConnection
import re
import sys


def get(port, path, *types):
    # A direct connection follows neither proxies nor redirects.
    with closing(HTTPConnection("127.0.0.1", port, timeout=10)) as connection:
        connection.request("GET", path)
        with connection.getresponse() as response:
            mime = response.headers.get_content_type()
            if response.status != 200:
                raise SystemExit(f"{path}: HTTP {response.status}, expected 200")
            if mime not in types:
                raise SystemExit(f"{path}: unexpected content type {mime}")
            body = response.read().decode("utf-8-sig").strip()
            if not body:
                raise SystemExit(f"{path}: empty response")
            return body


class Node(HTMLParser):
    port = 8484
    path = "/sign-in"

    def __init__(self):
        super().__init__()
        self.main = False
        self.modules = []
        self.preloads = []
        self.styles = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "div" and attrs.get("id") == "main":
            self.main = True
        elif tag == "script" and attrs.get("type") == "module":
            self.modules.append(attrs.get("src"))
        elif tag == "link" and attrs.get("rel") == "modulepreload":
            self.preloads.append(attrs.get("href"))
        elif tag == "link" and attrs.get("rel") == "stylesheet":
            self.styles.append(attrs.get("href"))

    def check(self):
        if not self.main or not self.modules or not self.styles:
            raise SystemExit("/sign-in: missing #main, module or stylesheet")
        for path in self.modules + self.preloads:
            self.check_asset(path, "js", "text/javascript", "application/javascript")
        for path in self.styles:
            self.check_asset(path, "css", "text/css")

    def check_asset(self, path, suffix, *types):
        if not path or not re.fullmatch(rf"/assets/([\w-]+/)*[\w.-]+\.{suffix}", path, re.ASCII):
            raise SystemExit(f"/sign-in: expected a local .{suffix} asset")
        if get(self.port, path, *types).startswith("<"):
            raise SystemExit(f"{path}: markup instead of .{suffix}")


class Central(HTMLParser):
    # Central renders its own login form and does not ship the node's interface.
    port = 8485
    path = "/central/sign-in"
    fields = None
    login = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "form":
            login = attrs.get("method") == "post" and attrs.get("action") == self.path
            self.fields = set() if login else None
        elif tag == "input" and self.fields is not None:
            self.fields.add((attrs.get("name"), attrs.get("type", "text")))

    def handle_endtag(self, tag):
        if tag == "form" and self.fields is not None:
            if {("name", "text"), ("password", "password")} <= self.fields:
                self.login = True
            self.fields = None

    def check(self):
        if not self.login:
            raise SystemExit("/central/sign-in: missing sign-in form")


if __name__ == "__main__":
    if sys.argv[1:] == ["node"]:
        page = Node()
    elif sys.argv[1:] == ["central"]:
        page = Central()
    else:
        raise SystemExit(f"usage: {sys.argv[0]} node|central")
    page.feed(get(page.port, page.path, "text/html"))
    page.close()
    page.check()
