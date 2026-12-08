// Feeds the record from `webRequest`, and puts the page scripts into recorded tabs.
import { browser, isFirefox } from "./browser.ts";
import type { PageReport, RecordStore } from "./records.ts";
import type { HeaderList } from "./protocol.ts";

export interface Watched {
  /** The extension records this tab. */
  tab(id: number): boolean;
  /** The person allowed the origin of this address. */
  url(url: string): boolean;
}

function headerList(headers: chrome.webRequest.HttpHeader[] | undefined): HeaderList {
  return (headers ?? []).map((header) => [header.name.toLowerCase(), header.value ?? ""]);
}

function requestText(body: chrome.webRequest.OnBeforeRequestDetails["requestBody"]): string | undefined {
  if (body?.formData) {
    const pairs = Object.entries(body.formData).flatMap(([name, values]) =>
      (values as unknown[]).filter((v) => typeof v === "string").map((v): [string, string] => [name, v as string]),
    );
    return new URLSearchParams(pairs).toString();
  }
  const parts = body?.raw?.flatMap((part) => (part.bytes ? [new Uint8Array(part.bytes)] : [])) ?? [];
  if (!parts.length) return undefined;
  try {
    const decoder = new TextDecoder("utf-8", { fatal: true });
    return parts.map((part) => decoder.decode(part, { stream: true })).join("");
  } catch {
    return undefined;
  }
}

/** Registers the listeners. Call it at the top level, so that events wake the background page. */
export function listen(store: RecordStore, watched: Watched, ready: Promise<unknown>): void {
  // The screenshot permission covers all sites, so the browser also shows requests to others.
  const recorded = (details: { tabId: number; url: string }): boolean =>
    watched.tab(details.tabId) && watched.url(details.url);
  const filter: chrome.webRequest.RequestFilter = {
    urls: ["<all_urls>"],
    types: ["main_frame", "sub_frame", "xmlhttprequest"],
  };
  // Chrome hides Cookie, Origin and Referer without "extraHeaders"; Firefox refuses the word.
  const extra = isFirefox() ? [] : ["extraHeaders"];

  browser.webRequest.onBeforeRequest.addListener(
    (details) => {
      if (recorded(details)) {
        store.begin(details.requestId, details.tabId, details.method, details.url, requestText(details.requestBody));
      }
      return undefined;
    },
    filter,
    ["requestBody"],
  );
  browser.webRequest.onSendHeaders.addListener(
    (details) => {
      if (recorded(details)) store.requestHeaders(details.requestId, headerList(details.requestHeaders));
    },
    filter,
    ["requestHeaders", ...extra] as `${chrome.webRequest.OnSendHeadersOptions}`[],
  );
  browser.webRequest.onResponseStarted.addListener(
    (details) => {
      if (recorded(details)) {
        store.response(details.requestId, details.statusCode, headerList(details.responseHeaders));
      }
    },
    filter,
    ["responseHeaders", ...extra] as `${chrome.webRequest.OnResponseStartedOptions}`[],
  );

  // The page scripts go in as early as the browser allows. Requests made before are recorded by
  // `webRequest` only, without their response bodies.
  browser.webNavigation.onCommitted.addListener((details) => {
    void ready.then(() => {
      if (details.frameId === 0 && recorded(details)) inject(details.tabId);
    });
  });
}

export function inject(tab: number): void {
  const target = { tabId: tab };
  // Both calls are sent at once, so that the wrapper does not wait for the relay.
  const calls = [
    browser.scripting.executeScript({ target, files: ["relay.js"], injectImmediately: true }),
    browser.scripting.executeScript({ target, files: ["wrapper.js"], world: "MAIN", injectImmediately: true }),
  ];
  // A page that is not allowed, or already gone, has no recorded bodies.
  void Promise.allSettled(calls);
}

/** A message of the relay script. The page controls its content, so each field is checked. */
export function pageReport(value: unknown): PageReport | undefined {
  const report = value as Partial<PageReport> | undefined;
  const headers = (list: unknown): list is HeaderList =>
    Array.isArray(list) &&
    list.every((pair) => Array.isArray(pair) && pair.length === 2 && pair.every((v) => typeof v === "string"));
  if (
    typeof report?.method !== "string" ||
    typeof report.url !== "string" ||
    !/^https?:\/\//.test(report.url) ||
    !URL.canParse(report.url) ||
    typeof report.status !== "number" ||
    !headers(report.request_headers) ||
    !headers(report.response_headers) ||
    (report.request_body !== undefined && typeof report.request_body !== "string") ||
    (report.response_body !== undefined && typeof report.response_body !== "string")
  ) {
    return undefined;
  }
  return report as PageReport;
}
