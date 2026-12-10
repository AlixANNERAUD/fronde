import { describe, expect, it } from "vitest";
import { hrefPath, looksLikeFile, workPath, withoutLine } from "./paths";

const ROOT = "/srv/fronde/agent";

describe("paths of the working folder", () => {
  it("reads a relative path and an absolute path inside the folder", () => {
    expect(workPath("notes/a.md", ROOT)).toBe("notes/a.md");
    expect(workPath("./notes//a.md", ROOT)).toBe("notes/a.md");
    expect(workPath(`${ROOT}/notes/a.md`, ROOT)).toBe("notes/a.md");
    expect(workPath("../images/a.png", ROOT, "notes/b")).toBe("notes/images/a.png");
  });

  it("refuses what leads outside the folder or is no path", () => {
    for (const path of [
      "",
      "..",
      "../a",
      "a/../../b",
      "/etc/passwd",
      `${ROOT}x/a`,
      `${ROOT}/../token`,
      `${ROOT}`,
      "https://example.test/a.md",
      "notes/",
      "a\nb",
    ]) {
      expect(workPath(path, ROOT), path).toBeUndefined();
    }
    expect(workPath(`${ROOT}/a`, undefined)).toBeUndefined();
  });

  it("reads a link's target and drops a line number", () => {
    expect(hrefPath("Budget%20de%20mai.md#total")).toBe("Budget de mai.md");
    expect(hrefPath("src/main.rs:42")).toBe("src/main.rs");
    expect(hrefPath("a%ZZ")).toBeUndefined();
    expect(withoutLine("src/main.rs:42:7")).toBe("src/main.rs");
  });

  it("asks only about code that could be a file", () => {
    expect(looksLikeFile("notes/a")).toBe(true);
    expect(looksLikeFile("Cargo.toml")).toBe(true);
    expect(looksLikeFile("cargo build")).toBe(false);
    expect(looksLikeFile("HashMap")).toBe(false);
  });
});
