import { expect, it } from "vitest";
import { isChangeHistory, isTurnFor, patchLines } from "./changes";

it("keeps the original and new line numbers across hunks and a missing final newline", () => {
  expect(patchLines("@@ -12 +12,2 @@\n same\n+more\n@@ -71,2 +72 @@\n one\n---gone\n\\ No newline at end of file\n"))
    .toEqual([
      { text: "@@ -12 +12,2 @@" },
      { text: " same", before: 12, after: 12 },
      { text: "+more", after: 13 },
      { text: "@@ -71,2 +72 @@" },
      { text: " one", before: 71, after: 72 },
      { text: "---gone", before: 72 },
      { text: "\\ No newline at end of file" },
    ]);
});

const summary = { seq: 4, files: 1, additions: 1, deletions: 1, partial: false };
const file = { path: "test.rs", change: "modified", patch: "@@ -1 +1 @@\n-old\n+new\n", additions: 1, deletions: 1 };
const detail = { seq: 4, files: [file], partial: false };

it("distinguishes confirmed empty histories from missing or ambiguous summaries", () => {
  expect(isChangeHistory({ project: false, turns: [] })).toBe(true);
  expect(isChangeHistory({ project: true, turns: [] })).toBe(true);
  // Completion order is not prompt order: a queued wake can finish after a larger seq.
  expect(isChangeHistory({ project: true, turns: [summary, { ...summary, seq: 9 }] })).toBe(true);
  for (const body of [null, 401, [], { turns: [] }, { project: true }, { project: "false", turns: [] },
    { project: false, turns: [summary] }, { project: true, turns: [summary, summary] },
    ...[null, {}, { ...summary, seq: 0 }, { ...summary, seq: 2 ** 53 }, { ...summary, files: -1 },
      { ...summary, additions: 1.5 }, { ...summary, deletions: "1" }, { ...summary, partial: null }]
      .map(row => ({ project: true, turns: [row] })),
  ]) expect(isChangeHistory(body)).toBe(false);
});

it("matches a saved detail to the summary, including partial observations and empty files", () => {
  expect(isTurnFor(detail, summary)).toBe(true);
  const empty = { ...summary, files: 0, additions: 0, deletions: 0 };
  for (const partial of [false, true]) {
    expect(isTurnFor({ seq: 4, partial, files: [] }, { ...empty, partial })).toBe(true);
  }
  expect(isTurnFor({ ...detail, files: [{ ...file, change: "added", patch: "", additions: 0, deletions: 0 }] },
    { ...empty, files: 1 })).toBe(true);
  for (const body of [null, [], { ...detail, seq: 1 }, { ...detail, partial: true }, { ...detail, files: [] },
    ...[null, {}, { ...file, change: "unread" }, { ...file, path: "" }, { ...file, patch: null },
      { ...file, additions: 0 }, { ...file, deletions: 2 }, { ...file, patch: "" }]
      .map(row => ({ ...detail, files: [row] })),
  ]) expect(isTurnFor(body, summary)).toBe(false);
  expect(isTurnFor({ ...detail, files: [file, file] }, { ...summary, files: 2, additions: 2, deletions: 2 })).toBe(false);
});

it("numbers only complete saved hunks and never guesses a missing context line", () => {
  const from = (patch: string, change = "modified", additions = 1, deletions = 1) => isTurnFor(
    { ...detail, files: [{ ...file, patch, change, additions, deletions }] }, { ...summary, additions, deletions },
  );
  const hunk = "@@ -7,2 +7,2 @@\n keep\n-old\n+new\n";
  expect(from(hunk)).toBe(true);
  expect(from("@@ -0,0 +1 @@\n+new\r\n", "added", 1, 0)).toBe(true);
  expect(from("@@ -1 +0,0 @@\n-old\n\\ No newline at end of file\n", "deleted", 0, 1)).toBe(true);
  expect(from(hunk + "@@ -19 +19 @@\n-last\n\\ No newline at end of file\n+end\n\\ No newline at end of file\n", "modified", 2, 2)).toBe(true);
  for (const patch of [hunk.replace(" keep\n", ""), "-old\n+new\n", hunk.replace("-7,2", "-0,2"),
    hunk.replace("+7,2", "+8,2"), hunk.replace(" keep", " 1\n 2"), hunk.slice(0, -1),
    hunk.replace(" keep", "unframed"), hunk.replace("-7,2", "-9007199254740992,2"),
    hunk + "@@ -7 +7 @@\n", hunk + "\n", "\\ No newline at end of file\n" + hunk,
  ]) expect(from(patch), patch).toBe(false);
  expect(from(hunk, "added")).toBe(false);
  expect(from(hunk, "deleted")).toBe(false);
});
