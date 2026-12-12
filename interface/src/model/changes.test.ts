import { expect, it } from "vitest";
import { patchLines } from "./changes";

it("keeps the original and new line numbers across hunks and a missing final newline", () => {
  expect(patchLines("@@ -12 +12,2 @@\n same\n+more\n@@ -71,2 +72 @@\n---gone\n\\ No newline at end of file\n one\n"))
    .toEqual([
      { text: "@@ -12 +12,2 @@" },
      { text: " same", before: 12, after: 12 },
      { text: "+more", after: 13 },
      { text: "@@ -71,2 +72 @@" },
      { text: "---gone", before: 71 },
      { text: "\\ No newline at end of file" },
      { text: " one", before: 72, after: 72 },
    ]);
});
