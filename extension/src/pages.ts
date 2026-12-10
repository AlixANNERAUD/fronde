// The `page` requests.
import { browser } from "./browser.ts";
import { type Gate, originOf } from "./gate.ts";
import type { PageCommand, PageOutcome } from "./page_command.ts";
import { MAX_BODY_BYTES, type PageRequest, RequestError } from "./protocol.ts";
import { type FetchValue, runFetch, type RunnerDependencies } from "./runner.ts";
import { delay, type Tabs } from "./tabs.ts";

const DEFAULT_TIMEOUT_MS = 30_000;

export interface PageDependencies {
  tabs: Tabs;
  gate: Gate;
  runner: RunnerDependencies;
  /** Asks the person for the permission that screenshots need. */
  allowScreenshots(request: PageRequest): Promise<void>;
  /** Registers a secret before it is typed, so that nothing shows it to the node afterwards. */
  redactSecret(secret: string): void;
}

function required(value: string | undefined, field: string): string {
  if (!value) throw new RequestError("invalid_request", `Send "${field}".`);
  return value;
}

/** An owned tab whose current origin the person allowed. */
async function allowedTab(request: { tab?: number }, { tabs, gate }: PageDependencies) {
  const tab = await tabs.get(request.tab);
  await gate.require(originOf(tab.url));
  return tab;
}

/** The tab can navigate between the check of its origin and a script: the script checks again. */
const moved = (origin: string): RequestError =>
  new RequestError("tab_moved", `The tab left ${origin}: take a new snapshot, then try again.`);

/** The origin that a secret was asked for, which must be the tab's. */
function secretOrigin(request: PageRequest, url: string): string {
  let wanted: string;
  try {
    wanted = new URL(required(request.origin, "origin")).origin;
  } catch (error) {
    if (error instanceof RequestError) throw error;
    throw new RequestError("invalid_request", 'Send "origin" as scheme://host[:port].');
  }
  const current = originOf(url);
  if (current !== wanted) {
    throw new RequestError(
      "invalid_request",
      `This secret is for ${wanted}, but the tab is on ${current}: ask the user again with user_secret and ` +
        `origin "${current}", or go to ${wanted}.`,
    );
  }
  return wanted;
}

async function inPage(
  tab: { id: number; url: string },
  command: PageCommand,
  dependencies: PageDependencies,
  pinned?: string,
): Promise<Record<string, unknown>> {
  const target = { tabId: tab.id };
  const origin = pinned ?? originOf(tab.url);
  await browser.scripting.executeScript({ target, files: ["page.js"] });
  // Check the tab's origin right before passing command (which may carry a secret) to the page.
  const current = await allowedTab({ tab: tab.id }, dependencies);
  if (originOf(current.url) !== origin) throw moved(origin);
  if (command.secret && command.text) dependencies.redactSecret?.(command.text);
  const [injected] = await browser.scripting.executeScript({
    target,
    func: (given: PageCommand, expected: string) =>
      location.origin === expected
        ? (globalThis as unknown as { frondePage(c: PageCommand): PageOutcome }).frondePage(given)
        : "moved",
    args: [command, origin],
  });
  if (injected?.result === "moved") throw moved(origin);
  const outcome = injected?.result as PageOutcome | undefined;
  if (!outcome) throw new RequestError("failed", "The page did not answer: it may be loading. Wait, then try again.");
  if (!outcome.ok) throw new RequestError(outcome.code, outcome.message);
  return outcome.value;
}

async function landed(tab: number, { tabs, gate }: PageDependencies) {
  await tabs.loaded(tab);
  const { url, title } = await tabs.get(tab);
  await gate.require(originOf(url));
  return { tab, url, title: title ?? "" };
}

async function wait(request: PageRequest, dependencies: PageDependencies) {
  const timeout = request.timeout_ms ?? DEFAULT_TIMEOUT_MS;
  const end = Date.now() + timeout;
  const late = new RequestError("timeout", `Nothing appeared in ${timeout} ms: take a snapshot to see the page.`);
  if (!request.selector && !request.text) {
    const tab = await allowedTab(request, dependencies);
    if (!(await dependencies.tabs.loaded(tab.id, timeout))) throw late;
    await dependencies.tabs.get(tab.id);
    return {};
  }
  for (;;) {
    try {
      const tab = await allowedTab(request, dependencies);
      const command: PageCommand = { action: "wait" };
      if (request.selector) command.selector = request.selector;
      if (request.text) command.text = request.text;
      if ((await inPage(tab, command, dependencies))["found"]) return {};
    } catch (error) {
      // A page that is loading takes no script, and a sign-in may pass through another site.
      const transient =
        !(error instanceof RequestError) || ["failed", "tab_moved", "origin_not_permitted"].includes(error.code);
      if (!transient || Date.now() >= end) throw error;
    }
    if (Date.now() >= end) throw late;
    await delay(250);
  }
}

async function screenshot(request: PageRequest, dependencies: PageDependencies) {
  let tab = await allowedTab(request, dependencies);
  if (!(await browser.permissions.contains({ origins: ["<all_urls>"] }))) {
    await dependencies.allowScreenshots(request);
    tab = await allowedTab(request, dependencies);
  }
  await browser.tabs.update(tab.id, { active: true });
  await delay(300);
  const image = await browser.tabs.captureVisibleTab(tab.windowId, { format: "png" });
  // The picture can be of a tab that the owner selected meanwhile, a paused one included.
  const [front] = await browser.tabs.query({ active: true, windowId: tab.windowId });
  if (front?.id !== tab.id) throw new RequestError("failed", "Another tab came to the front: take the screenshot again.");
  // The tab may show another site by now.
  await allowedTab(request, dependencies);
  const body = image.slice(image.indexOf(",") + 1);
  if (body.length > (MAX_BODY_BYTES * 4) / 3) {
    throw new RequestError("too_large", "The screenshot is too large: make the window smaller.");
  }
  return { mime: "image/png", body };
}

function fileName(value: FetchValue): string {
  const disposition = value.headers.find(([name]) => name.toLowerCase() === "content-disposition")?.[1] ?? "";
  const named = /filename\*?=(?:UTF-8'')?"?([^";]+)/i.exec(disposition)?.[1];
  const last = new URL(value.url).pathname.split("/").pop();
  const name = named || last || "download";
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

/** The address of the download that a click starts. The browser's own copy is cancelled. */
async function downloadStarted(tab: string, click: () => Promise<unknown>, timeout: number): Promise<string> {
  const origin = originOf(tab);
  let found: (url: string) => void = () => undefined;
  const started = new Promise<string>((resolve) => (found = resolve));
  const listener = (item: chrome.downloads.DownloadItem): void => {
    const url = item.finalUrl || item.url;
    // Not a download that the person started on another site at the same time. A `data:` address
    // names no origin, so only its referrer tells where it comes from.
    const ours = [url, item.url, item.referrer ?? ""].some(
      (address) => address.startsWith(`${origin}/`) || address.startsWith(`blob:${origin}/`),
    );
    if (!ours) return;
    void browser.downloads
      .cancel(item.id)
      .then(() => browser.downloads.erase({ id: item.id }))
      .catch(() => undefined);
    found(url);
  };
  browser.downloads.onCreated.addListener(listener);
  try {
    await click();
    const late = delay(timeout).then(() => {
      throw new RequestError("timeout", "The click started no download: take a snapshot to see the page.");
    });
    return await Promise.race([started, late]);
  } finally {
    browser.downloads.onCreated.removeListener(listener);
  }
}

/** Reads a `blob:` or `data:` address, which only the page itself can reach. */
async function readInPage(tab: { id: number; url: string }, url: string) {
  const origin = originOf(tab.url);
  const [injected] = await browser.scripting.executeScript({
    target: { tabId: tab.id },
    func: async (address: string, limit: number, expected: string) => {
      if (location.origin !== expected) return "moved";
      const blob = await (await fetch(address)).blob();
      const reader = new FileReader();
      const encoded = await new Promise<string>((resolve, reject) => {
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(blob.slice(0, limit));
      });
      return { mime: blob.type, body: encoded.slice(encoded.indexOf(",") + 1), truncated: blob.size > limit };
    },
    args: [url, MAX_BODY_BYTES, origin],
  });
  if (injected?.result === "moved") throw moved(origin);
  const result = injected?.result as { mime: string; body: string; truncated: boolean } | undefined;
  if (!result) throw new RequestError("failed", "The page could not read its own download.");
  return result;
}

async function download(request: PageRequest, dependencies: PageDependencies) {
  const tab = await allowedTab(request, dependencies);
  let url = request.url;
  if (!url) {
    const command: PageCommand = { action: "click" };
    if (request.ref) command.ref = request.ref;
    if (request.selector) command.selector = request.selector;
    // A link that holds its own file needs no click. Firefox also names no referrer for the
    // download of a `data:` address, so a click could not tell it from another site's.
    const href = String((await inPage(tab, { ...command, action: "link" }, dependencies))["href"] ?? "");
    url = /^(data|blob):/.test(href)
      ? href
      : // Only the click opens the window in which a new tab becomes Fronde's: the wait for the
        // download, which the agent sets, must not keep it open.
        await dependencies.tabs.act(tab.id, () =>
          downloadStarted(
            tab.url,
            () => dependencies.tabs.click(tab.id, () => inPage(tab, command, dependencies)),
            request.timeout_ms ?? DEFAULT_TIMEOUT_MS,
          ),
        );
    // The owner can have paused the tab during the click.
    await dependencies.tabs.get(tab.id);
  }
  if (url.startsWith("blob:") || url.startsWith("data:")) {
    return { url: url.slice(0, 200), filename: "download", ...(await readInPage(tab, url)) };
  }
  const value = await runFetch({ method: "GET", url }, dependencies.runner);
  if (value.status >= 400) throw new RequestError("failed", `The site answered ${value.status} to the download.`);
  const mime = value.headers.find(([name]) => name.toLowerCase() === "content-type")?.[1] ?? "";
  return { url: value.url, mime, filename: fileName(value), body: value.body, truncated: value.truncated };
}

export async function runPage(request: PageRequest, dependencies: PageDependencies): Promise<unknown> {
  const { tabs, gate } = dependencies;
  switch (request.action) {
    case "tabs":
      return { tabs: await tabs.list() };
    case "open": {
      const url = required(request.url, "url");
      await gate.require(originOf(url));
      const id = await tabs.open(url, { focus: false, recorded: true });
      return tabs.act(id, () => landed(id, dependencies));
    }
    case "navigate": {
      const url = required(request.url, "url");
      await gate.require(originOf(url));
      const tab = await tabs.get(request.tab);
      return tabs.act(tab.id, async () => {
        await browser.tabs.update(tab.id, { url });
        return landed(tab.id, dependencies);
      });
    }
    case "close": {
      const { id } = await tabs.get(request.tab);
      if (tabs.given(id)) {
        throw new RequestError(
          "invalid_request",
          "The user gave this tab: do not close it. Leave it open. They take it back in the extension.",
        );
      }
      await browser.tabs.remove(id);
      return {};
    }
    case "wait":
      return wait(request, dependencies);
    case "screenshot":
      return screenshot(request, dependencies);
    case "download":
      return download(request, dependencies);
    case "snapshot":
    case "click":
    case "type": {
      const tab = await allowedTab(request, dependencies);
      const command: PageCommand = { action: request.action };
      let pinned: string | undefined;
      if (request.mode) command.mode = request.mode;
      if (request.ref) command.ref = request.ref;
      if (request.selector) command.selector = request.selector;
      if (request.action === "type") {
        if (request.text === undefined) throw new RequestError("invalid_request", 'Send "text".');
        command.text = request.text;
        command.secret = request.secret === true;
        command.submit = request.submit === true;
        if (command.secret) pinned = secretOrigin(request, tab.url);
      }
      if (request.action === "snapshot") return inPage(tab, command, dependencies);
      const run = async () => inPage(await allowedTab(request, dependencies), command, dependencies, pinned);
      // Only a click, or a submitted form, can make the page open a tab for Fronde.
      return request.action === "click" || command.submit ? tabs.click(tab.id, run) : tabs.act(tab.id, run);
    }
    default:
      throw new RequestError("unsupported", `Unknown page action "${request.action}": update the extension.`);
  }
}
