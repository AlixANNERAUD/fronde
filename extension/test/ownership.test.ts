import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { Approvals } from "../src/approvals.ts";
import { giveTab, type Offer } from "../src/given_tabs.ts";
import { type PageDependencies, runPage } from "../src/pages.ts";
import type { PageRequest } from "../src/protocol.ts";
import { Vault } from "../src/placeholders.ts";
import { RecordStore } from "../src/records.ts";
import { handleRequest, type RequestDependencies } from "../src/requests.ts";
import { CLICK_OPENS_MS, Tabs } from "../src/tabs.ts";
import { memoryGate } from "./helpers.ts";

const browser = vi.hoisted(() => {
  const listeners: Record<string, ((...args: any[]) => void)[]> = { removed: [], target: [], committed: [] };
  const event = (name: string) => ({ addListener: (listener: (...args: any[]) => void) => listeners[name]!.push(listener) });
  // The tabs that the browser has open. Tab 9 is the person's.
  const open = new Map<number, { url: string; title: string }>();
  const closed: number[] = [];
  Object.assign(globalThis, {
    frondePage: () => ({ ok: true, value: {} }),
    location: { origin: "https://bank.example" },
    chrome: {
      runtime: {},
      storage: { session: { get: async () => ({}), set: async () => undefined } },
      webNavigation: { onCommitted: event("committed"), onCreatedNavigationTarget: event("target") },
      tabs: {
        onRemoved: event("removed"),
        get: async (id: number) => {
          const tab = open.get(id);
          if (!tab) throw new Error("no tab");
          return { id, ...tab, status: "complete" };
        },
        remove: async (id: number) => closed.push(id),
      },
      scripting: {
        executeScript: async ({ func, args }: { func?: (...args: unknown[]) => unknown; args?: unknown[] }) => [
          { result: func && (await func(...args!)) },
        ],
      },
    },
  });
  return { open, closed, listeners, fire: (name: string, ...args: unknown[]) => listeners[name]!.forEach((l) => l(...args)) };
});

const bank = "https://bank.example";
let tabs: Tabs;
let gate: ReturnType<typeof memoryGate>;

const page = (request: Omit<PageRequest, "type" | "id">) =>
  runPage({ type: "page", id: "1", ...request }, { tabs, gate } as unknown as PageDependencies);
const owns = (id: number) => tabs.ids().includes(id);
const injected: number[] = [];
const give = (offer: Offer, granted = true) =>
  giveTab(offer, { gate, tabs, granted: async () => granted, inject: (id) => injected.push(id) });

/** A new tab, as a page opens it: a link, `window.open` or a form. */
async function pageOpens(source: number, id: number): Promise<void> {
  browser.open.set(id, { url: `${bank}/${id}`, title: `Page ${id}` });
  browser.fire("target", { sourceTabId: source, tabId: id });
  await tabs.ready;
}

beforeEach(async () => {
  for (const list of Object.values(browser.listeners)) list.length = 0;
  browser.open.clear();
  browser.closed.length = injected.length = 0;
  browser.open.set(1, { url: `${bank}/accounts`, title: "Accounts" });
  browser.open.set(9, { url: `${bank}/mine`, title: "Mine" });
  gate = memoryGate([bank]);
  await gate.sync();
  tabs = new Tabs();
  tabs.listen();
  await tabs.ready;
  // A tab that Fronde opened.
  tabs["set"](1, { recorded: true, url: `${bank}/accounts` });
});

afterEach(() => vi.useRealTimers());

describe("the tabs that Fronde owns", () => {
  test.each<Omit<PageRequest, "type" | "id">>([
    { action: "click", selector: "button" },
    { action: "type", selector: "input", text: "x", submit: true },
  ])("take what a page opens during $action", async (command) => {
    vi.useFakeTimers();
    await page({ ...command, tab: 1 });
    await vi.advanceTimersByTimeAsync(CLICK_OPENS_MS - 1);
    await pageOpens(1, 2);
    expect(owns(2)).toBe(true);
    expect(tabs.recorded(2)).toBe(true);
    // The pop-up of the pop-up needs a click in the pop-up.
    await pageOpens(2, 3);
    expect(owns(3)).toBe(false);
  });

  test("leave what the person opens from one of them", async () => {
    vi.useFakeTimers();
    // A middle click on a link, while Fronde does nothing.
    await pageOpens(1, 2);
    // A command that cannot click.
    await page({ action: "type", tab: 1, selector: "input", text: "x" });
    await pageOpens(1, 3);
    // A click that is long past.
    await page({ action: "click", tab: 1, selector: "a" });
    await vi.advanceTimersByTimeAsync(CLICK_OPENS_MS);
    await pageOpens(1, 4);
    // A new tab of the person (Ctrl+T) sends no such event, even during a click. A tab of theirs
    // that opens a page is not owned either.
    await page({ action: "click", tab: 1, selector: "a" });
    await pageOpens(9, 5);
    expect(tabs.ids()).toEqual([1]);
  });

  test("take a tab that the person gives, but never close it", async () => {
    expect(await give({ tab: 9, origin: bank })).toBe(true);
    expect(tabs.recorded(9)).toBe(true);
    expect(injected).toEqual([9]);
    expect(await page({ action: "tabs" })).toEqual({
      tabs: [
        { tab: 1, url: `${bank}/accounts`, title: "Accounts" },
        { tab: 9, url: `${bank}/mine`, title: "Mine" },
      ],
    });
    await expect(page({ action: "close", tab: 9 })).rejects.toMatchObject({
      code: "invalid_request",
      message: expect.stringContaining("do not close it"),
    });
    await page({ action: "close", tab: 1 });
    expect(browser.closed).toEqual([1]);
    // A pop-up of a click there is Fronde's own: it can close it.
    await page({ action: "click", tab: 9, selector: "a" });
    await pageOpens(9, 2);
    await page({ action: "close", tab: 2 });
    expect(browser.closed).toEqual([1, 2]);
  });

  test("take no tab without the permission, or that left the site", async () => {
    expect(await give({ tab: 9, origin: bank }, false)).toBe(false);
    expect(await give({ tab: 9, origin: "https://other.example" })).toBe(false);
    expect(owns(9)).toBe(false);
    expect(injected).toEqual([]);
  });

  test("resume a paused tab that the person gives again, and keep its kind", async () => {
    browser.open.set(1, { url: `${bank}/accounts`, title: "Accounts" });
    tabs.pause(1, true);
    expect(await give({ tab: 1, origin: bank })).toBe(true);
    expect(tabs.recorded(1)).toBe(true);
    await page({ action: "close", tab: 1 });
    expect(browser.closed).toEqual([1]);
  });

  test("lose a tab that the person takes back", async () => {
    await give({ tab: 9, origin: bank });
    const records = new RecordStore(new Vault());
    records.begin("a", 9, "GET", `${bank}/mine`);
    records.begin("b", 1, "GET", `${bank}/accounts`);
    expect(tabs.release(9)).toBe(true);
    records.forget(9);
    expect(records.query().records.map((entry) => entry.tab)).toEqual([1]);
    await expect(page({ action: "snapshot", tab: 9 })).rejects.toMatchObject({ code: "no_such_tab" });
    expect(tabs.recorded(9)).toBe(false);
    expect(tabs.release(9)).toBe(false);
  });
});

describe("a request for the person's tab", () => {
  function dependencies() {
    const approvals = new Approvals(() => undefined);
    const result = {
      gate,
      approvals,
      handedTab: async (id: number) => {
        const tab = await tabs.get(id);
        return { tab: id, url: tab.url, title: tab.title ?? "" };
      },
    } as unknown as RequestDependencies;
    return { result, approvals };
  }
  const request = { type: "request_tab", id: "7", from: "Budget", reason: "Read the invoice" } as const;
  const listed = async (approvals: Approvals) => {
    await vi.waitFor(() => expect(approvals.list()).toHaveLength(1));
    return approvals.list()[0]!;
  };

  test("answers with the tab that the person gives", async () => {
    const { result, approvals } = dependencies();
    const asked = handleRequest(request, result);
    const pending = await listed(approvals);
    expect(pending).toMatchObject({ kind: "tab", from: "Budget", reason: "Read the invoice", patterns: [] });
    expect(owns(9)).toBe(false);
    expect(await give({ tab: 9, origin: bank })).toBe(true);
    pending.tab = 9;
    approvals.answer("7", true);
    await expect(asked).resolves.toEqual({ tab: 9, url: `${bank}/mine`, title: "Mine" });
  });

  test.each([false, undefined, "cancelled"] as const)("gives nothing when the answer is %s", async (answer) => {
    const { result, approvals } = dependencies();
    const asked = handleRequest(request, result);
    await listed(approvals);
    approvals.answer("7", answer);
    await expect(asked).rejects.toMatchObject({ code: "declined" });
    expect(owns(9)).toBe(false);
  });
});
