import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { Approvals } from "../src/approvals.ts";
import { markOf, pillClick } from "../src/marks.ts";
import { type PageDependencies, runPage } from "../src/pages.ts";
import { Vault } from "../src/placeholders.ts";
import type { PageRequest } from "../src/protocol.ts";
import { RecordStore } from "../src/records.ts";
import { handleRequest, type RequestDependencies } from "../src/requests.ts";
import { Signals } from "../src/signals.ts";
import { ACT_SHOWN_MS, Tabs } from "../src/tabs.ts";
import { memoryGate } from "./helpers.ts";

const browser = vi.hoisted(() => {
  const listeners: Record<string, ((...args: any[]) => void)[]> = { removed: [], target: [], committed: [] };
  const event = (name: string) => ({ addListener: (listener: (...args: any[]) => void) => listeners[name]!.push(listener) });
  const calls = {
    injected: [] as number[],
    sent: [] as [number, unknown][],
    badge: new Map<number, string | null>(),
    // The tabs that the browser has open. Tab 9 belongs to the person.
    open: new Map<number, { url: string; title: string }>(),
  };
  Object.assign(globalThis, {
    chrome: {
      runtime: {},
      storage: { session: { get: async () => ({}), set: async () => undefined } },
      webNavigation: { onCommitted: event("committed"), onCreatedNavigationTarget: event("target") },
      tabs: {
        onRemoved: event("removed"),
        get: async (id: number) => {
          const tab = calls.open.get(id);
          if (!tab) throw new Error("no tab");
          return { id, ...tab, status: "complete" };
        },
        remove: async (id: number) => calls.open.delete(id),
        sendMessage: async (id: number, message: unknown) => calls.sent.push([id, message]),
      },
      scripting: { executeScript: async ({ target }: { target: { tabId: number } }) => calls.injected.push(target.tabId) },
      action: {
        setBadgeText: async ({ tabId, text }: { tabId: number; text: string | null }) => calls.badge.set(tabId, text),
        setBadgeBackgroundColor: async () => undefined,
        setTitle: async () => undefined,
      },
    },
  });
  return { calls, fire: (name: string, ...args: unknown[]) => listeners[name]!.forEach((l) => l(...args)), listeners };
});

const bank = "https://bank.example";
let tabs: Tabs;
let gate: ReturnType<typeof memoryGate>;

/** A tab that Fronde opened, from the pop-up of a tab that it already has. */
async function owned(id: number, recorded = true): Promise<void> {
  browser.calls.open.set(id, { url: `${bank}/${id}`, title: `Page ${id}` });
  tabs["set"](id, { recorded, url: "" });
  browser.fire("committed", { tabId: id, frameId: 0, url: `${bank}/${id}` });
  await tabs.ready;
}

const mark = (id: number) => tabs.mark(id, (url) => gate.holds(url));
const page = (request: Omit<PageRequest, "type" | "id">) =>
  runPage({ type: "page", id: "1", ...request }, { tabs, gate } as unknown as PageDependencies);

beforeEach(async () => {
  for (const list of Object.values(browser.listeners)) list.length = 0;
  browser.calls.injected.length = browser.calls.sent.length = 0;
  browser.calls.badge.clear();
  browser.calls.open.clear();
  browser.calls.open.set(9, { url: `${bank}/mine`, title: "Mine" });
  gate = memoryGate([bank]);
  await gate.sync();
  tabs = new Tabs();
  tabs.listen();
  await tabs.ready;
});

afterEach(() => vi.useRealTimers());

describe("the state of a tab", () => {
  test("marks only a tab that Fronde opened", async () => {
    await owned(1);
    expect(mark(1)).toBe("observe");
    expect(mark(9)).toBeUndefined();
    await expect(page({ action: "click", tab: 9, selector: "a" })).rejects.toMatchObject({ code: "no_such_tab" });
    expect(tabs.pause(9, true)).toBeUndefined();
    expect(mark(9)).toBeUndefined();
    // A sign-in tab is not recorded, and a site that is not allowed is not recorded either.
    await owned(2, false);
    expect(mark(2)).toBeUndefined();
    await gate.forget(bank);
    expect(mark(1)).toBeUndefined();
  });

  test("shows observe, act and paused in turn", async () => {
    vi.useFakeTimers();
    await owned(1);
    const during = await tabs.act(1, async () => mark(1));
    expect(during).toBe("act");
    expect(mark(1)).toBe("act");
    await vi.advanceTimersByTimeAsync(ACT_SHOWN_MS);
    expect(mark(1)).toBe("observe");
    tabs.pause(1, true);
    expect(mark(1)).toBe("paused");
    expect(tabs.recorded(1)).toBe(false);
    tabs.pause(1, false);
    expect(mark(1)).toBe("observe");
    expect(markOf({ recorded: false, paused: true }, true, false)).toBe("paused");
  });

  test("keeps the pause across a navigation, and gives it to a pop-up", async () => {
    vi.useFakeTimers();
    await owned(1);
    // The owner pauses just after the click that opens the pop-up.
    await tabs.click(1, async () => undefined);
    tabs.pause(1, true);
    browser.fire("committed", { tabId: 1, frameId: 0, url: `${bank}/next` });
    await tabs.ready;
    expect(mark(1)).toBe("paused");
    browser.calls.open.set(3, { url: `${bank}/popup`, title: "Popup" });
    browser.fire("target", { sourceTabId: 1, tabId: 3 });
    await tabs.ready;
    expect(mark(3)).toBe("paused");
    // The pause ends when the tab closes.
    browser.fire("removed", 1);
    await tabs.ready;
    expect(mark(1)).toBeUndefined();
  });

  test("refuses every command on a paused tab", async () => {
    await owned(1);
    tabs.pause(1, true);
    const commands: Omit<PageRequest, "type" | "id">[] = [
      { action: "navigate", url: `${bank}/other` },
      { action: "close" },
      { action: "snapshot" },
      { action: "click", selector: "a" },
      { action: "type", selector: "input", text: "x" },
      { action: "wait" },
      { action: "wait", text: "x" },
      { action: "screenshot" },
      { action: "download", selector: "a" },
    ];
    for (const command of commands) {
      await expect(page({ ...command, tab: 1 }), command.action).rejects.toMatchObject({
        code: "paused",
        message: expect.stringContaining("Reprendre"),
      });
    }
    expect(browser.calls.open.has(1)).toBe(true);
    expect(await page({ action: "tabs" })).toEqual({ tabs: [{ tab: 1, url: "", title: "", paused: true }] });

    const dependencies = {
      gate,
      approvals: new Approvals(() => undefined),
      records: new RecordStore(new Vault()),
      refusePaused: (id: number) => tabs.refusePaused(id),
    } as unknown as RequestDependencies;
    await expect(handleRequest({ type: "requests", id: "1", tab: 1 }, dependencies)).rejects.toMatchObject({
      code: "paused",
    });
  });
});

describe("what the owner sees", () => {
  test("puts the pill and a badge on owned tabs only", async () => {
    await owned(1);
    await owned(2, false);
    let pending = 0;
    const signals = new Signals({ tabs, gate, pending: () => pending });
    await signals.showAll();
    expect(browser.calls.injected).toEqual([1]);
    expect(browser.calls.sent).toContainEqual([1, { kind: "indicator", mark: "observe" }]);
    expect(browser.calls.sent).toContainEqual([2, { kind: "indicator", mark: null }]);
    expect(browser.calls.badge.get(1)).toBe("●");
    expect(browser.calls.badge.get(2)).toBeNull();
    expect(browser.calls.badge.has(9)).toBe(false);

    tabs.pause(1, true);
    await signals.show(1);
    expect(browser.calls.badge.get(1)).toBe("II");
    // The badge of the tab must not hide what waits for the person.
    pending = 2;
    await signals.show(1);
    expect(browser.calls.badge.get(1)).toBe("2");
  });

  test("takes only a trusted click on the pill", () => {
    expect(pillClick({ isTrusted: false }, "paused")).toBeUndefined();
    expect(pillClick({ isTrusted: false }, "observe")).toBeUndefined();
    expect(pillClick({ isTrusted: true }, "observe")).toBe(true);
    expect(pillClick({ isTrusted: true }, "act")).toBe(true);
    expect(pillClick({ isTrusted: true }, "paused")).toBe(false);
  });
});
