// The launcher uses the web interface's existing jsdom test dependency, never a real node.
import { strict as assert } from "node:assert";
import { readFileSync } from "node:fs";
import test from "node:test";
import { JSDOM } from "jsdom";
import { start } from "../../crates/mobile/ui/launcher.mjs";

const html = readFileSync(new URL("../../crates/mobile/ui/index.html", import.meta.url), "utf8");

function page() {
  const { window } = new JSDOM(html);
  const { document } = window;
  const opened = [];
  start(document, (url) => opened.push(url));
  const get = (id) => document.getElementById(id);
  function check(text) {
    get("address").value = text;
    get("check").click();
  }
  return { document, get, check, opened };
}

test("no connection before review and explicit confirmation of the canonical destination", () => {
  for (const [input, expected] of [
    ["  HTTPS://Desk.Example:443  ", "https://desk.example/"],
    ["https://home.example:8443/central", "https://home.example:8443/central/"],
    ["https://192.168.10.3:8443/", "https://192.168.10.3:8443/"],
  ]) {
    const { document, get, check, opened } = page();
    assert.equal(get("address").value, "");
    assert.equal(document.querySelector("input[type=password], iframe"), null);
    check(input);
    assert.deepEqual(opened, []);
    assert.equal(get("destination").textContent, expected);
    assert.equal(get("review").hidden, false);
    assert.equal(document.activeElement, get("destination"));
    get("open").click();
    get("open").click();
    assert.deepEqual(opened, [expected]);
  }
});

test("reject ambiguous, local and credential-bearing addresses without echoing them", () => {
  const { document, get, check, opened } = page();
  for (const input of [
    "", "http://desk.example", "desk.example", "https:desk.example", "https:///desk.example",
    "https://me:fixture@desk.example", "https://@desk.example", "https://desk.example:0",
    "https://desk.example:65536", "https://desk.example:", "https://desk.example/path/..",
    "https://desk.example/central/enter?token=fixture", "https://desk.example/?", "https://desk.example/#",
    "https://desk.example\\@other.example", "https://desk.%65xample", "https://desk..example",
    "https://-desk.example", "https://desk.example.", "https://localhost", "https://tauri.localhost",
    "https://127.0.0.2", "https://127.1", "https://[::1]", "https://0xC0A80001", "https://0.0.0.0",
    "tauri://localhost", "file:///tmp/chat", "javascript:alert(1)", "https://desk.example:12 34",
  ]) {
    check(input);
    assert.equal(get("review").hidden, true, input);
    assert.ok(get("error").textContent.length, input);
    assert.equal(get("address").getAttribute("aria-invalid"), "true");
    assert.equal(document.activeElement, get("address"));
    assert.doesNotMatch(document.body.textContent, /fixture/);
    get("open").click();
  }
  assert.deepEqual(opened, []);
});

test("editing cancels the previous choice, including after an invalid edit", () => {
  const { document, get, check, opened } = page();
  check("https://old.example");
  get("edit").click();
  assert.equal(document.activeElement, get("address"));
  check("https://old.example/?token=fixture");
  get("open").click();
  assert.deepEqual(opened, []);
  check("https://new.example");
  assert.equal(get("error").textContent, "");
  get("open").click();
  assert.deepEqual(opened, ["https://new.example/"]);
});

test("the launcher does not expose a failed navigation's details", () => {
  const { document } = new JSDOM(html).window;
  start(document, () => { throw new Error("sensitive detail"); });
  document.getElementById("address").value = "https://desk.example";
  document.getElementById("check").click();
  document.getElementById("open").click();
  assert.match(document.getElementById("status").textContent, /Impossible/);
  assert.doesNotMatch(document.body.textContent, /sensitive detail/);
  assert.equal(document.getElementById("open").disabled, false);
});
