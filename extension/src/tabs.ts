// The tabs that the extension opened. It acts on no other tab. They share one window, in a tab
// group "Fronde" where the browser has tab groups.
import { browser, isFirefox } from "./browser.ts";
import { RequestError } from "./protocol.ts";

const LOAD_TIMEOUT_MS = 30_000;

export interface OwnedTab {
  /** False while the person signs in: nothing is recorded then. */
  recorded: boolean;
  /** The last address that the tab committed. The browser hides it for origins without permission. */
  url: string;
}

interface Stored {
  window?: number;
  tabs: [number, OwnedTab][];
}

export const delay = (milliseconds: number): Promise<void> =>
  new Promise((resolve) => setTimeout(resolve, milliseconds));

export class Tabs {
  private window: number | undefined;
  private readonly owned = new Map<number, OwnedTab>();
  // Two tabs asked at once must not open two windows.
  private opening: Promise<unknown> = Promise.resolve();
  readonly ready: Promise<void>;

  constructor() {
    this.ready = browser.storage.session.get("tabs").then((stored) => {
      const state = stored["tabs"] as Stored | undefined;
      this.window = state?.window;
      for (const [id, tab] of state?.tabs ?? []) this.owned.set(id, tab);
    });
  }

  /** Registers the listeners. Call it at the top level, so that events wake the background page. */
  listen(): void {
    browser.tabs.onCreated.addListener((tab) => {
      void this.ready.then(() => {
        const opener = tab.openerTabId === undefined ? undefined : this.owned.get(tab.openerTabId);
        // A sign-in pop-up or a link in a new tab stays under the same rules as its opener.
        if (opener && tab.id !== undefined) this.set(tab.id, { recorded: opener.recorded, url: "" });
      });
    });
    browser.tabs.onRemoved.addListener((id) => {
      void this.ready.then(() => {
        if (this.owned.delete(id)) this.save();
      });
    });
    browser.webNavigation.onCommitted.addListener((details) => {
      void this.ready.then(() => {
        const tab = this.owned.get(details.tabId);
        if (tab && details.frameId === 0) this.set(details.tabId, { ...tab, url: details.url });
      });
    });
  }

  recorded(id: number): boolean {
    return this.owned.get(id)?.recorded === true;
  }

  record(id: number): void {
    const tab = this.owned.get(id);
    if (tab) this.set(id, { ...tab, recorded: true });
  }

  /** The tab, or an error: the node may only name tabs that the extension opened. */
  async get(id: number | undefined, includeSignIn = false): Promise<chrome.tabs.Tab & { id: number; url: string }> {
    await this.ready;
    const owned = id === undefined ? undefined : this.owned.get(id);
    const tab = owned && (owned.recorded || includeSignIn) && (await browser.tabs.get(id!).catch(() => undefined));
    if (!owned || !tab) {
      throw new RequestError("no_such_tab", 'No such tab: open one with the "open" action, or list them with "tabs".');
    }
    return { ...tab, id: id!, url: tab.url || owned.url };
  }

  async list(): Promise<(chrome.tabs.Tab & { id: number; url: string })[]> {
    await this.ready;
    const tabs = await Promise.all([...this.owned.keys()].map((id) => this.get(id).catch(() => undefined)));
    return tabs.filter((tab) => tab !== undefined);
  }

  open(url: string, options: { focus: boolean; recorded: boolean }): Promise<number> {
    const next = this.opening.then(() => this.create(url, options));
    this.opening = next.catch(() => undefined);
    return next;
  }

  /** Waits until the tab has loaded, at most `milliseconds`. */
  async loaded(id: number, milliseconds = LOAD_TIMEOUT_MS): Promise<boolean> {
    const end = Date.now() + milliseconds;
    // A navigation that was just asked for has not started yet.
    await delay(200);
    while (Date.now() < end) {
      const tab = await browser.tabs.get(id).catch(() => undefined);
      if (!tab) return false;
      const url = this.owned.get(id)?.url;
      // A new tab is complete at about:blank before its first page.
      if (tab.status === "complete" && !tab.pendingUrl && url && url !== "about:blank") return true;
      await delay(100);
    }
    return false;
  }

  private async create(url: string, options: { focus: boolean; recorded: boolean }): Promise<number> {
    await this.ready;
    const exists = this.window !== undefined && (await browser.windows.get(this.window).catch(() => undefined));
    // The tab starts empty, so that it is owned and recorded before its first request.
    let id: number;
    if (exists) {
      id = (await browser.tabs.create({ windowId: this.window!, url: "about:blank", active: true })).id!;
      if (options.focus) await browser.windows.update(this.window!, { focused: true });
    } else {
      // Firefox cannot open a window without focus, and takes a title prefix.
      const created = await browser.windows.create({
        url: "about:blank",
        ...(isFirefox() ? ({ titlePreface: "[Fronde] " } as object) : { focused: options.focus }),
      });
      this.window = created!.id;
      id = created!.tabs![0]!.id!;
    }
    this.set(id, { recorded: options.recorded, url: "" });
    await this.group(id);
    // The browser can lose a navigation that is asked before the empty page has loaded.
    for (let tries = 0; tries < 100 && (await browser.tabs.get(id)).status !== "complete"; tries++) await delay(50);
    await browser.tabs.update(id, { url });
    return id;
  }

  private async group(id: number): Promise<void> {
    try {
      const groups = await browser.tabGroups.query({ windowId: this.window!, title: "Fronde" });
      const group = await browser.tabs.group(
        groups[0] ? { tabIds: id, groupId: groups[0].id } : { tabIds: id, createProperties: { windowId: this.window! } },
      );
      await browser.tabGroups.update(group, { title: "Fronde" });
    } catch {
      // No tab groups (older Firefox, some forks): the separate window marks the tabs.
    }
  }

  private set(id: number, tab: OwnedTab): void {
    this.owned.set(id, tab);
    this.save();
  }

  private save(): void {
    const state: Stored = { tabs: [...this.owned] };
    if (this.window !== undefined) state.window = this.window;
    void browser.storage.session.set({ tabs: state });
  }
}
