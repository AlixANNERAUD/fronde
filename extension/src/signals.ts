// Shows the owner the state of each tab that Fronde opened: the pill in the page and the badge of
// the toolbar icon.
import { browser } from "./browser.ts";
import type { Gate } from "./gate.ts";
import { COLORS, GLYPHS, type IndicatorMessage, LABELS, type Mark } from "./marks.ts";
import type { Tabs } from "./tabs.ts";

/** The badge of the requests that wait for the person. */
export const BADGE_COLOR = "#b91c1c";

export interface SignalDependencies {
  tabs: Pick<Tabs, "ids" | "mark">;
  gate: Pick<Gate, "holds">;
  /** The number of requests that wait for the person. */
  pending(): number;
}

export class Signals {
  private readonly dependencies: SignalDependencies;

  constructor(dependencies: SignalDependencies) {
    this.dependencies = dependencies;
  }

  async show(id: number): Promise<void> {
    const mark = this.mark(id);
    const pending = this.dependencies.pending();
    // A tab's badge hides the global one: it must still count what waits. `null` gives the global one back.
    const text = mark ? (pending ? String(pending) : GLYPHS[mark]) : null;
    // A tab that closed or a page that is not allowed refuses these.
    await Promise.allSettled([
      browser.action.setBadgeText({ tabId: id, text: text as string }),
      browser.action.setBadgeBackgroundColor({ tabId: id, color: mark ? COLORS[mark] : BADGE_COLOR }),
      browser.action.setTitle({ tabId: id, title: mark ? LABELS[mark] : "Fronde" }),
      this.pill(id, mark),
    ]);
  }

  async showAll(): Promise<void> {
    await Promise.all(this.dependencies.tabs.ids().map((id) => this.show(id)));
  }

  private mark(id: number): Mark | undefined {
    return this.dependencies.tabs.mark(id, (url) => this.dependencies.gate.holds(url));
  }

  private async pill(id: number, mark: Mark | undefined): Promise<void> {
    // A tab with nothing to show gets no script. A page that is not allowed takes none, but it can
    // still hold the pill of an earlier injection.
    if (mark) {
      await browser.scripting
        .executeScript({ target: { tabId: id }, files: ["indicator.js"], injectImmediately: true })
        .catch(() => undefined);
    }
    // The state can have changed during the injection.
    const message: IndicatorMessage = { kind: "indicator", mark: this.mark(id) ?? null };
    await browser.tabs.sendMessage(id, message, { frameId: 0 });
  }
}
