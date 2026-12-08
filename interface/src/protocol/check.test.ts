import { describe, expect, it } from "vitest";
import { check, checkTitle } from "./check";
import type { Card, Response } from "./generated";
import vectors from "./vectors.json";

/** Expands `{"$repeat": c, "$times": n}`, as the Rust test shortens long strings. */
function expand(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(expand);
  if (value === null || typeof value !== "object") return value;
  if ("$repeat" in value && "$times" in value) {
    return (value.$repeat as string).repeat(value.$times as number);
  }
  return Object.fromEntries(Object.entries(value).map(([key, item]) => [key, expand(item)]));
}

describe("check agrees with the server's rules", () => {
  it.each(vectors.answers.map((vector, index) => ({ index, vector })))(
    "answer $index",
    ({ vector }) => {
      const card = expand(vector.card) as Card;
      const response = expand(vector.response) as Response;
      expect(check(card, response)).toEqual(vector.invalid);
    },
  );

  it.each(vectors.titles.map((vector, index) => ({ index, vector })))("title $index", ({ vector }) => {
    const result = checkTitle(expand(vector.title) as string);
    if ("kept" in vector) expect(result).toEqual({ title: expand(vector.kept) });
    else expect(result).toEqual({ error: vector.error });
  });
});
