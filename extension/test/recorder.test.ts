import { describe, expect, test, vi } from "vitest";
import { Vault } from "../src/placeholders.ts";
import { listen } from "../src/recorder.ts";
import { RecordStore } from "../src/records.ts";
import { memoryGate } from "./helpers.ts";

type Listener = (details: Record<string, unknown>) => unknown;

const browser = vi.hoisted(() => {
  const listeners: Record<string, (details: Record<string, unknown>) => unknown> = {};
  const event = (name: string) => ({ addListener: (listener: (typeof listeners)[string]) => (listeners[name] = listener) });
  const executeScript = vi.fn(async () => []);
  Object.assign(globalThis, {
    chrome: {
      runtime: {},
      webRequest: {
        onBeforeRequest: event("request"),
        onSendHeaders: event("headers"),
        onResponseStarted: event("response"),
      },
      webNavigation: { onCommitted: event("committed") },
      scripting: { executeScript },
    },
  });
  return { listeners: listeners as Record<string, Listener>, executeScript };
});

const bank = "https://bank.example";

describe("recording", () => {
  test("records and injects only on an allowed origin", async () => {
    // The browser holds the permission for all sites, as after a screenshot.
    const gate = memoryGate();
    await gate.approve(bank);
    const records = new RecordStore(new Vault());
    listen(records, { tab: (id) => id === 1, url: (url) => gate.holds(url) }, Promise.resolve());
    const send = async (url: string): Promise<void> => {
      const details = { tabId: 1, frameId: 0, requestId: "7", method: "GET", url, statusCode: 200 };
      for (const name of ["request", "headers", "response", "committed"]) browser.listeners[name]!(details);
      await Promise.resolve();
    };

    await send("https://other.example/private");
    expect(records.query().records).toEqual([]);
    expect(browser.executeScript).not.toHaveBeenCalled();

    await send(`${bank}/accounts`);
    expect(records.query().records.map((entry) => entry.url)).toEqual([`${bank}/accounts`]);
    expect(browser.executeScript).toHaveBeenCalledTimes(2);
  });
});
