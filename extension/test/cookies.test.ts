import { describe, expect, test, vi } from "vitest";
import { exportCookies } from "../src/cookies.ts";

const jar = vi.hoisted(() => {
  const cookie = (name: string, domain: string, secure = false) => ({
    name,
    value: "v",
    domain,
    path: "/",
    secure,
    httpOnly: true,
    hostOnly: !domain.startsWith("."),
    sameSite: "lax",
  });
  const cookies = [
    cookie("own", "app.bank.example", true),
    cookie("parent", ".bank.example"),
    cookie("child", "admin.app.bank.example"),
    cookie("child-domain", ".admin.app.bank.example"),
    cookie("parent-host", "bank.example"),
    cookie("lookalike", ".pp.bank.example"),
  ];
  // The browser answers a query with more than the origin receives.
  Object.assign(globalThis, { chrome: { cookies: { getAll: async () => cookies } } });
  return cookies;
});

describe("cookie export", () => {
  test("keeps only the cookies that the origin receives", async () => {
    const names = async (origin: string) => (await exportCookies([origin])).map((cookie) => cookie.name);
    expect(jar.length).toBe(6);
    expect(await names("https://app.bank.example")).toEqual(["own", "parent"]);
    expect(await names("http://app.bank.example")).toEqual(["parent"]);
  });
});
