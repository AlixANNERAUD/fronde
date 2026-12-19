import { afterEach, expect, it, vi } from "vitest";
import { previewRoutine } from "./routines";

afterEach(() => vi.unstubAllGlobals());

const report = {
  matched: [[1, 2]], left_only: [2], right_only: [1, 3], ambiguous_left: [], ambiguous_right: [],
};

it.each([
  ["null", null],
  ["an error string in a successful response", "missing"],
  ["a missing category", { matched: [[1, 2]] }],
  ["a missing submitted line", { ...report, right_only: [1] }],
  ["a line counted in two categories", { ...report, left_only: [], ambiguous_left: [1] }],
  ["a repeated line in a category", { ...report, right_only: [1, 1] }],
  ["an out-of-range left line", { ...report, matched: [[3, 2]] }],
  ["a zero right line", { ...report, right_only: [0, 3] }],
  ["a fractional line", { ...report, right_only: [1, 2.5] }],
  ["a nonnumeric line", { ...report, left_only: ["private reference"] }],
  ["an incomplete pair", { ...report, matched: [[1]] }],
  ["an oversized pair", { ...report, matched: [[1, 2, 3]] }],
])("returns no result for %s instead of trusting an HTTP success", async (_, body) => {
  vi.stubGlobal("fetch", async () => Response.json(body));
  expect(await previewRoutine("v1", "A\nB\n", "C\nA\nD")).toBe("failed");
});

it.each([202, 206])("does not display an accepted or partial reply (%i) as the final preview", async status => {
  vi.stubGlobal("fetch", async () => Response.json(report, { status }));
  expect(await previewRoutine("v1", "A\nB", "C\nA\nD")).toBe("failed");
});

it("keeps all occurrences of repeated references even when no pair is unique", async () => {
  const duplicates = {
    matched: [], left_only: [], right_only: [2], ambiguous_left: [1, 2], ambiguous_right: [1],
  };
  vi.stubGlobal("fetch", async () => Response.json(duplicates));
  expect(await previewRoutine("v1", "A\nA\n", "A\nD\n")).toEqual(duplicates);
});
