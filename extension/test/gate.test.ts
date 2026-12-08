import { describe, expect, test } from "vitest";
import { hostPattern, originOf } from "../src/gate.ts";
import { memoryGate } from "./helpers.ts";

const bank = "https://bank.example";

describe("permission gating", () => {
  test("needs both the approval and the browser permission", async () => {
    await expect(memoryGate([], ["<all_urls>"]).require(bank)).rejects.toMatchObject({
      code: "origin_not_permitted",
      origin: bank,
    });
    await expect(memoryGate([bank], []).require(bank)).rejects.toMatchObject({ code: "origin_not_permitted" });
    await expect(memoryGate([bank], [`${bank}/*`]).require(bank)).resolves.toBeUndefined();
  });

  test("keeps approvals made at the same time", async () => {
    const gate = memoryGate();
    await Promise.all([gate.approve("https://b.example"), gate.approve("https://a.example")]);
    expect(await gate.approved()).toEqual(["https://a.example", "https://b.example"]);
    await gate.forget("https://a.example");
    expect(await gate.allows("https://a.example")).toBe(false);
    expect(await gate.allows("https://b.example")).toBe(true);
  });

  test("an approval covers one origin, a host permission every port", async () => {
    const gate = memoryGate([`${bank}:8443`]);
    expect(await gate.allows(bank)).toBe(false);
    expect(hostPattern(`${bank}:8443`)).toBe(`${bank}/*`);
  });

  test("takes only http and https addresses", () => {
    expect(originOf("https://bank.example:443/a?b")).toBe(bank);
    for (const url of ["file:///etc/passwd", "javascript:alert(1)", "chrome://settings", "/a"]) {
      expect(() => originOf(url)).toThrow(expect.objectContaining({ code: "invalid_request" }));
    }
  });
});
