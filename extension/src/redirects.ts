// A redirect must not take a gateway request to an origin that is not allowed. `fetch` follows
// redirects by itself, so session rules stop the extension's own requests at each hop.
import { browser } from "./browser.ts";

const BLOCK_RULE = 1;
const EVENT_MS = 500;

/**
 * One rule blocks every request of the extension, and one rule per origin allows it again. A rule
 * that allows must stay below the rules that set headers, or the browser ignores those.
 */
export function originRules(origins: string[], initiator: string): chrome.declarativeNetRequest.Rule[] {
  const condition = {
    initiatorDomains: [initiator],
    resourceTypes: ["xmlhttprequest" as chrome.declarativeNetRequest.ResourceType],
  };
  const rule = (id: number, priority: number, type: "block" | "allow", urlFilter?: string) => ({
    id,
    priority,
    action: { type: type as chrome.declarativeNetRequest.RuleActionType },
    condition: urlFilter ? { ...condition, urlFilter } : condition,
  });
  return [
    rule(BLOCK_RULE, 1, "block"),
    // An address that starts with the origin and a slash has this scheme, host and port.
    ...origins.map((origin, index) => rule(BLOCK_RULE + 1 + index, 2, "allow", `|${origin}/`)),
  ];
}

export async function enforceOrigins(origins: string[]): Promise<void> {
  const rules = await browser.declarativeNetRequest.getSessionRules();
  await browser.declarativeNetRequest.updateSessionRules({
    removeRuleIds: rules.filter((rule) => rule.action.type !== "modifyHeaders").map((rule) => rule.id),
    addRules: originRules(origins, new URL(browser.runtime.getURL("")).hostname),
  });
}

export interface Redirects {
  /** Where the request was last redirected. Ask after the request failed. */
  target(): Promise<string | undefined>;
  stop(): void;
}

/** A blocked hop only fails `fetch`. This tells where the request wanted to go. */
export function watchRedirects(url: string): Redirects {
  let request: string | undefined;
  let last: string | undefined;
  let arrived = (): void => undefined;
  const first = new Promise<void>((resolve) => (arrived = resolve));
  const listener = (details: chrome.webRequest.OnBeforeRedirectDetails): undefined => {
    // The extension's own requests have no tab.
    if (details.tabId !== -1 || (request ? details.requestId !== request : details.url !== url)) return;
    request = details.requestId;
    last = details.redirectUrl;
    arrived();
  };
  browser.webRequest.onBeforeRedirect.addListener(listener, { urls: ["<all_urls>"], types: ["xmlhttprequest"] });
  return {
    target: async () => {
      // The event and the failure of `fetch` come separately.
      await Promise.race([first, new Promise((resolve) => setTimeout(resolve, EVENT_MS))]);
      return last;
    },
    stop: () => browser.webRequest.onBeforeRedirect.removeListener(listener),
  };
}
