import { describe, expect, it } from "vitest";
import type { Field } from "../protocol/generated";
import { draftOf, localDateTime, OTHER, responseOf, withOffset, type Draft } from "./answer";

const options = [{ label: "Mealie" }, { label: "Seerr" }];
const choice = (multi: boolean): Field => ({
  type: "choice",
  key: "c",
  question: "?",
  options,
  multi,
  other: true,
  required: false,
});
const number: Field = { type: "number", key: "n", title: "N", integer: false, required: false };
const text: Field = { type: "text", key: "t", title: "T", required: false };
const secret: Field = { type: "secret", key: "s", title: "S", required: false };

const answer = (fields: Field[], drafts: Partial<Draft>[], typed = "") =>
  responseOf(
    fields,
    fields.map((field, index) => ({ ...draftOf(field), ...drafts[index] })),
    () => typed,
  );

describe("answers", () => {
  it("leaves out what is blank", () => {
    expect(answer([choice(false), number, text, secret], [])).toEqual({
      response: { type: "form", values: {} },
    });
  });

  it("takes the picks in the card's order, and « Autre » with its text", () => {
    expect(
      answer([choice(true)], [{ ticked: ["Seerr", "Mealie"], otherTicked: true, other: "x", note: " n " }]),
    ).toEqual({
      response: {
        type: "form",
        values: { c: { selected: ["Mealie", "Seerr"], other: "x", note: "n" } },
      },
    });
    expect(answer([choice(false)], [{ radio: OTHER, other: "x" }])).toMatchObject({
      response: { values: { c: { selected: [], other: "x" } } },
    });
  });

  it("reads a French decimal, and asks rather than guess a thousand", () => {
    expect(answer([number], [{ text: " 3,5 " }])).toMatchObject({
      response: { values: { n: 3.5 } },
    });
    for (const typed of ["1,000", "1.000", "1.234,5"]) {
      expect(answer([number], [{ text: typed }])).toMatchObject({
        invalid: { key: "n", message: expect.stringContaining("ambigu") },
      });
    }
    for (const typed of ["douze", "0x10", "Infinity", "1 000"]) {
      expect(answer([number], [{ text: typed }])).toMatchObject({
        invalid: { key: "n", message: "Saisis un nombre, comme 12 ou 3,5." },
      });
    }
  });

  it("reads a secret's box only when it holds something", () => {
    expect(answer([secret], [], "hunter2")).toEqual({
      response: { type: "form", values: { s: { secret: "hunter2" } } },
    });
  });

  it("starts from the defaults", () => {
    expect(draftOf({ ...number, default: 3 }).text).toBe("3");
    expect(draftOf({ type: "toggle", key: "o", title: "O", default: true }).on).toBe(true);
    expect(draftOf({ ...text, format: "date_time", default: "demain" }).text).toBe("");
  });

  it("keeps the instant of a date and time through the box", () => {
    const sent = withOffset("2026-11-17T14:30");
    expect(sent).toMatch(/^2026-11-17T14:30:00[+-]\d\d:\d\d$/);
    expect(localDateTime(sent)).toBe("2026-11-17T14:30");
  });
});
