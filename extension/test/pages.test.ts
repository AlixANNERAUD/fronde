import { afterEach, describe, expect, test, vi } from "vitest";
import { type PageDependencies, runPage } from "../src/pages.ts";
import { memoryGate } from "./helpers.ts";

const browser = vi.hoisted(() => {
  const page = vi.fn(() => ({ ok: true, value: {} }));
  Object.assign(globalThis, {
    frondePage: page,
    chrome: {
      runtime: {},
      scripting: {
        // Runs the function in this process, as the page would run it.
        executeScript: async ({ func, args }: { func?: (...args: unknown[]) => unknown; args?: unknown[] }) => [
          { result: func && (await func(...args!)) },
        ],
      },
    },
  });
  return { page };
});

const bank = "https://bank.example";
const dependencies = {
  gate: memoryGate([bank]),
  tabs: { get: async () => ({ id: 1, url: `${bank}/accounts` }) },
} as unknown as PageDependencies;
const click = () => runPage({ type: "page", id: "1", action: "click", tab: 1, selector: "button" }, dependencies);

afterEach(() => vi.unstubAllGlobals());

describe("page driving", () => {
  test("acts on the page only while the tab is on the checked origin", async () => {
    vi.stubGlobal("location", { origin: bank });
    await expect(click()).resolves.toEqual({});
    expect(browser.page).toHaveBeenCalledOnce();

    // The tab navigated after the check.
    vi.stubGlobal("location", { origin: "https://other.example" });
    await expect(click()).rejects.toMatchObject({ code: "failed" });
    expect(browser.page).toHaveBeenCalledOnce();
  });
});
