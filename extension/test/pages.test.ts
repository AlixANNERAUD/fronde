import { afterEach, describe, expect, test, vi } from "vitest";
import { type PageDependencies, runPage } from "../src/pages.ts";
import { memoryGate } from "./helpers.ts";

const browser = vi.hoisted(() => {
  const page = vi.fn((_command?: unknown): { ok: boolean; value: Record<string, unknown> } => ({
    ok: true,
    value: {},
  }));
  const listeners: ((item: object) => void)[] = [];
  const cancelled: number[] = [];
  Object.assign(globalThis, {
    frondePage: page,
    chrome: {
      runtime: {},
      downloads: {
        onCreated: {
          addListener: (listener: (item: object) => void) => listeners.push(listener),
          removeListener: () => listeners.splice(0),
        },
        cancel: async (id: number) => cancelled.push(id),
        erase: async () => [],
      },
      scripting: {
        // Runs the function in this process, as the page would run it.
        executeScript: async ({ func, args }: { func?: (...args: unknown[]) => unknown; args?: unknown[] }) => [
          { result: func && (await func(...args!)) },
        ],
      },
    },
  });
  return { page, listeners, cancelled };
});

const bank = "https://bank.example";
const dependencies = {
  gate: memoryGate([bank]),
  tabs: {
    get: async () => ({ id: 1, url: `${bank}/accounts` }),
    act: (_id: number, run: () => unknown) => run(),
  },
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

  test("takes no data download of another site", async () => {
    vi.stubGlobal("location", { origin: bank });
    const url = "data:text/plain,mine";
    // The person starts a download on another site while the click runs.
    browser.page.mockImplementationOnce(() => ({ ok: true, value: { href: "" } }));
    browser.page.mockImplementationOnce(() => {
      browser.listeners[0]!({ id: 7, url, referrer: "https://other.example/" });
      browser.listeners[0]!({ id: 8, url, referrer: "" });
      return { ok: true, value: {} };
    });
    const request = { type: "page", id: "1", action: "download", tab: 1, selector: "a", timeout_ms: 20 } as const;
    await expect(runPage(request, dependencies)).rejects.toMatchObject({ code: "timeout" });
    expect(browser.cancelled).toEqual([]);
  });

  test("reads the file of a download link without a click", async () => {
    vi.stubGlobal("location", { origin: bank });
    browser.page.mockClear();
    browser.page.mockImplementationOnce(() => ({ ok: true, value: { href: "data:text/plain,held" } }));
    vi.stubGlobal(
      "FileReader",
      class {
        result = "data:text/plain;base64,aGVsZA==";
        onload: () => void = () => undefined;
        readAsDataURL(): void {
          queueMicrotask(() => this.onload());
        }
      },
    );
    const request = { type: "page", id: "1", action: "download", tab: 1, selector: "a" } as const;
    await expect(runPage(request, dependencies)).resolves.toMatchObject({ mime: "text/plain", body: "aGVsZA==" });
    expect(browser.page.mock.calls.map(([command]) => (command as { action: string }).action)).toEqual(["link"]);
  });
});
