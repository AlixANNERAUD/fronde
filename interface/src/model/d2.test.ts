import { describe, expect, it } from "vitest";
import { d2FanOut } from "./d2";

const pair = "Root -> A\nRoot -> B";

describe("D2 fan-out grammar", () => {
  it("allows simple names, indentation, CRLF and blank lines in source order", () => {
    expect(d2FanOut("\tNœud->École_2\r\n \t\r\nNœud \t-> École_1\t")).toEqual({
      root: "Nœud", leaves: ["École_2", "École_1"],
    });
  });

  it("bounds empty lines, source length and each key independently", () => {
    expect(d2FanOut(pair.padEnd(4096))).toBeDefined();
    expect(d2FanOut(pair.padEnd(4097))).toBeUndefined();
    expect(d2FanOut(pair + "\n".repeat(30))).toBeDefined();
    expect(d2FanOut(pair + "\n".repeat(31))).toBeUndefined();
    for (const n of [32, 33]) {
      const root = "X".repeat(n);
      const leaf = "Y".repeat(n);
      const accepted = n === 32;
      expect(!!d2FanOut(root + " -> A\n" + root + " -> B")).toBe(accepted);
      expect(!!d2FanOut(pair + "\nRoot -> " + leaf)).toBe(accepted);
    }
  });

  it.each([
    "", "\n\t", "A -> B\nA -> B", "B -> A\nB -> b", "A -> Œ\nA -> œ",
    "A -> S\nA -> ſ", "A -> I\nA -> İ", "Style -> A\nStyle -> B", "A -> É\nA -> Ｂ",
    "B -> A\nb -> D", "A -> B; A -> C", "A -> B\nA -- C", "A -> B\nA -> C: label",
    "A -> B\nA -> C # note", "A -> B\nA -> C.D", "A -> B\nA -> C {shape: image}",
    pair + "\nRoot -> ${variable}", pair + "\nRoot -> #comment", pair + "\nRoot -> 'X'",
    pair + "\nRoot -> Y\u200b", pair + "\nRoot -> @import", pair + "\nRoot -> C\u0000",
  ])("rejects ambiguous, unsupported or incomplete input as a whole (#%#)", (source) => {
    expect(d2FanOut(source)).toBeUndefined();
  });
});
