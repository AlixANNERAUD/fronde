import { describe, expect, test, vi } from "vitest";
import { forceHeaders } from "../src/force_headers.ts";

const rules = vi.hoisted(() => {
  const updates: { addRules?: unknown[] }[] = [];
  Object.assign(globalThis, {
    chrome: {
      runtime: { getURL: () => "chrome-extension://id/" },
      declarativeNetRequest: { updateSessionRules: async (update: (typeof updates)[number]) => updates.push(update) },
    },
  });
  return { updates };
});

const url = "https://bank.example/a";

describe("header rules", () => {
  test("make one request wait for another only when both set headers", async () => {
    const first = await forceHeaders(url, [["origin", "https://bank.example"]]);
    // A request without forced headers adds no rule and waits for none.
    await (await forceHeaders(url, []))();
    expect(rules.updates).toHaveLength(1);

    let started = false;
    const second = forceHeaders(url, [["referer", url]]).then((release) => {
      started = true;
      return release;
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(started).toBe(false);
    await first();
    await (await second)();
    expect(started).toBe(true);
  });
});
