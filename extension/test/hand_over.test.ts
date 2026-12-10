import { afterEach, describe, expect, test, vi } from "vitest";
import { isPairingAddress, offerFrom, readPairingPage } from "../src/hand_over.ts";

const code = "KMQF-TPWD-AJNH-RGCW";
const tab = "https://node.example/fronde/auth/browser/pair";
const page = { url: tab, code, secondsLeft: 600 };

afterEach(() => void vi.unstubAllGlobals());

describe("pairing page hand-over", () => {
  test("pairs with the address of the tab, a path prefix kept", () => {
    expect(offerFrom(tab, page)).toEqual({ nodeUrl: "https://node.example/fronde", code });
    expect(offerFrom("http://127.0.0.1:8484/auth/browser/pair", { ...page, url: "http://127.0.0.1:8484/auth/browser/pair" }))
      .toEqual({ nodeUrl: "http://127.0.0.1:8484", code });
  });

  test("ignores any other page", () => {
    expect(offerFrom("https://node.example/auth/browser", page)).toBeUndefined();
    expect(offerFrom(tab, null)).toBeUndefined();
    expect(isPairingAddress("not an address")).toBe(false);
  });

  test("refuses a code of another origin than the tab", () => {
    for (const url of [
      "https://other.example/fronde/auth/browser/pair",
      "http://node.example/fronde/auth/browser/pair",
      "https://node.example/auth/browser/pair",
      "about:blank",
    ]) {
      expect(() => offerFrom(tab, { ...page, url }), url).toThrow("La page a changé");
    }
  });

  test("refuses plain http outside this computer", () => {
    const url = "http://node.example/auth/browser/pair";
    expect(() => offerFrom(url, { ...page, url })).toThrow("https");
  });

  test("refuses an expired code and a text that is no code", () => {
    expect(() => offerFrom(tab, { ...page, secondsLeft: 0 })).toThrow("expiré");
    expect(() => offerFrom(tab, { ...page, secondsLeft: Number.NaN })).toThrow("expiré");
    expect(() => offerFrom(tab, { ...page, code: "<script>" })).toThrow("illisible");
  });

  test("counts the lifetime of the code from the load of the page", () => {
    const element = { textContent: code, dataset: { seconds: "600" } };
    vi.stubGlobal("document", { getElementById: (id: string) => (id === "fronde-pairing-code" ? element : null) });
    vi.stubGlobal("location", { href: tab });
    vi.stubGlobal("performance", { timeOrigin: Date.now() - 100_000 });
    const read = readPairingPage();
    expect(read).toMatchObject({ url: tab, code });
    expect(read?.secondsLeft).toBeCloseTo(500, 0);

    vi.stubGlobal("performance", { timeOrigin: Date.now() - 700_000 });
    expect(() => offerFrom(tab, readPairingPage())).toThrow("expiré");
  });
});
