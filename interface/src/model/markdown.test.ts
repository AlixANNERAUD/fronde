import { describe, expect, it } from "vitest";
import { highlight } from "./highlight";
import { grammarOf, imageHost, linkTarget } from "./markdown";

describe("a link of agent text", () => {
  it.each([
    "javascript:alert(1)",
    "JavaScript:alert(1)",
    "data:text/html,x",
    "file:///etc/passwd",
    "vbscript:x",
    "irc://example.test",
    "/auth/sign-out",
    "//evil.example/x",
    "src/main.rs",
    "#part",
    "",
    undefined,
  ])("shows %s as text", (href) => expect(linkTarget(href, "texte")).toBeUndefined());

  it("says the host of the address, or the address of an e-mail", () => {
    expect(linkTarget("https://evil.example:8443/a", "https://bank.example")).toEqual({
      destination: "evil.example:8443",
    });
    expect(linkTarget("mailto:a@evil.example", "écrire")).toEqual({ destination: "a@evil.example" });
  });

  it.each([
    ["https://example.test/a", "https://example.test/a"],
    ["http://www.example.test", "www.example.test"],
    ["mailto:a@example.test", "a@example.test"],
  ])("adds nothing when the text is the address %s", (href, text) =>
    expect(linkTarget(href, text)).toEqual({ destination: undefined }),
  );

  it("names the host that a user name or a look-alike hides", () => {
    const named = "https://bank.example@evil.example";
    expect(linkTarget(named, named)).toEqual({ destination: "evil.example" });
    expect(linkTarget("http://https://bank.example", "https://bank.example")).toEqual({ destination: "https" });
    // Markdown encodes the Cyrillic letter in the address, not in the text.
    expect(linkTarget("https://%D0%B0pple.example", "https://аpple.example")).toEqual({
      destination: "xn--pple-43d.example",
    });
  });
});

describe("an image of agent text", () => {
  it("links to web addresses only", () => {
    expect(imageHost("https://example.test/a.png")).toBe("example.test");
    expect(imageHost("data:image/png;base64,AAAA")).toBeUndefined();
    expect(imageHost("mailto:a@example.test")).toBeUndefined();
    expect(imageHost("a.png")).toBeUndefined();
  });
});

describe("code colours", () => {
  it("knows the usual names of the languages, and no other", () => {
    expect(grammarOf("RS", "x")).toBe("rust");
    expect(grammarOf("toml", "x")).toBe("ini");
    expect(grammarOf("constructor", "x")).toBeUndefined();
    expect(grammarOf("cobol", "x")).toBeUndefined();
    expect(grammarOf(undefined, "x")).toBeUndefined();
    expect(grammarOf("rust", "x".repeat(50_001))).toBeUndefined();
  });

  it("has a grammar for every name", () => {
    const names = [
      "rust", "ts", "js", "py", "sh", "console", "json", "toml", "yaml", "html", "css", "diff", "sql", "md",
    ];
    for (const name of names) {
      expect(() => highlight(grammarOf(name, "x") ?? "none", "x")).not.toThrow();
    }
  });
});
