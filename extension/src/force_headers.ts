// `fetch` cannot set Origin or Referer. A session rule sets them on the extension's own requests.
import { browser } from "./browser.ts";
import type { HeaderList } from "./protocol.ts";

// Above the identifiers of the rules of `redirects.ts`.
let nextRule = 1_000_000;
// One request at a time for one address, so that two rules never match the same request.
const busy = new Map<string, Promise<void>>();

/** Removes the rules that an earlier background page left. */
export async function clearRules(): Promise<void> {
  const rules = await browser.declarativeNetRequest.getSessionRules();
  await browser.declarativeNetRequest.updateSessionRules({
    removeRuleIds: rules.filter((rule) => rule.action.type === "modifyHeaders").map((rule) => rule.id),
  });
}

export async function forceHeaders(url: string, headers: HeaderList): Promise<() => Promise<void>> {
  while (busy.has(url)) await busy.get(url);
  let done = (): void => undefined;
  busy.set(url, new Promise((resolve) => (done = resolve)));
  const id = nextRule++;
  const release = async (): Promise<void> => {
    await browser.declarativeNetRequest.updateSessionRules({ removeRuleIds: [id] });
    busy.delete(url);
    done();
  };
  if (headers.length === 0) return release;
  try {
    await browser.declarativeNetRequest.updateSessionRules({
      addRules: [
        {
          id,
          // Above the rules that allow an origin, or the browser ignores it.
          priority: 3,
          action: {
            type: "modifyHeaders",
            requestHeaders: headers.map(([header, value]) => ({ header, operation: "set", value })),
          },
          condition: {
            urlFilter: `|${url}|`,
            initiatorDomains: [new URL(browser.runtime.getURL("")).hostname],
            resourceTypes: ["xmlhttprequest"],
          },
        },
      ],
    });
  } catch (error) {
    await release();
    throw error;
  }
  return release;
}
