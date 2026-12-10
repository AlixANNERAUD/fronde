// The tabs that the extension opened. It acts on no other tab. They share one window, in a tab
// group "Fronde" where the browser has tab groups.
import { browser, isFirefox } from "./browser.ts";
import { type Mark, markOf } from "./marks.ts";
import { RequestError } from "./protocol.ts";

const LOAD_TIMEOUT_MS = 30_000;
/** A click takes a few milliseconds: the owner must still see it. */
export const ACT_SHOWN_MS = 1_500;
const PAUSED =
  "The owner paused this tab. Ask them to resume it with \"Reprendre\" on the page or in the extension popup, then try again.";

export interface OwnedTab {
  /** False while the person signs in: nothing is recorded then. */
  recorded: boolean;
  /** The last address that the tab committed. The browser hides it for origins without permission. */
  url: string;
  /** The owner stopped Fronde on this tab. Nothing is recorded and no command runs. */
  paused?: boolean;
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
  private readonly acting = new Map<number, number>();
  /** Called each time the state of a tab can have changed. */
  changed: (id: number) => void = () => undefined;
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
        if (opener && tab.id !== undefined) this.set(tab.id, { ...opener, url: "" });
      });
    });
    browser.tabs.onRemoved.addListener((id) => {
      void this.ready.then(() => {
        if (!this.owned.delete(id)) return;
        this.save();
        this.changed(id);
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
    const tab = this.owned.get(id);
    return tab?.recorded === true && !tab.paused;
  }

  record(id: number): void {
    const tab = this.owned.get(id);
    if (tab) this.set(id, { ...tab, recorded: true });
  }

  /** Pauses or resumes an owned tab, and gives it back. A tab that is not owned stays so. */
  pause(id: number, paused: boolean): OwnedTab | undefined {
    const tab = this.owned.get(id);
    if (tab) this.set(id, { ...tab, paused });
    return this.owned.get(id);
  }

  refusePaused(id: number): void {
    if (this.owned.get(id)?.paused) throw new RequestError("paused", PAUSED);
  }

  ids(): number[] {
    return [...this.owned.keys()];
  }

  /** What the owner sees of the tab. `allowed` tells whether the person allowed an address. */
  mark(id: number, allowed: (url: string) => boolean): Mark | undefined {
    const tab = this.owned.get(id);
    return tab && markOf(tab, this.acting.has(id), allowed(tab.url));
  }

  /** Shows the tab as acted on while `run` runs, and for a moment after. */
  async act<T>(id: number, run: () => Promise<T>): Promise<T> {
    this.acting.set(id, (this.acting.get(id) ?? 0) + 1);
    this.changed(id);
    try {
      return await run();
    } finally {
      setTimeout(() => {
        const left = this.acting.get(id)! - 1;
        if (left) this.acting.set(id, left);
        else this.acting.delete(id);
        this.changed(id);
      }, ACT_SHOWN_MS);
    }
  }

  /** The tab, or an error: the node may only name tabs that the extension opened. */
  async get(id: number | undefined, includeSignIn = false): Promise<chrome.tabs.Tab & { id: number; url: string }> {
    await this.ready;
    const owned = id === undefined ? undefined : this.owned.get(id);
    const tab = owned && (owned.recorded || includeSignIn) && (await browser.tabs.get(id!).catch(() => undefined));
    if (!owned || !tab) {
      throw new RequestError("no_such_tab", 'No such tab: open one with the "open" action, or list them with "tabs".');
    }
    this.refusePaused(id!);
    return { ...tab, id: id!, url: tab.url || owned.url };
  }

  /** The tabs that the node can name. A paused tab shows no address and no title. */
  async list(): Promise<{ tab: number; url: string; title: string; paused?: true }[]> {
    const tabs = await this.overview();
    return tabs.flatMap(({ id, url, title, paused }) => {
      if (!this.owned.get(id)?.recorded) return [];
      return [paused ? { tab: id, url: "", title: "", paused } : { tab: id, url, title }];
    });
  }

  /** Every owned tab that is still open, for the owner. */
  async overview(): Promise<{ id: number; url: string; title: string; paused?: true }[]> {
    await this.ready;
    const tabs = await Promise.all(
      [...this.owned].map(async ([id, owned]) => {
        const tab = await browser.tabs.get(id).catch(() => undefined);
        if (!tab) return undefined;
        const entry = { id, url: tab.url || owned.url, title: tab.title ?? "" };
        return owned.paused ? { ...entry, paused: true as const } : entry;
      }),
    );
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
    this.changed(id);
  }

  private save(): void {
    const state: Stored = { tabs: [...this.owned] };
    if (this.window !== undefined) state.window = this.window;
    void browser.storage.session.set({ tabs: state });
  }
}
