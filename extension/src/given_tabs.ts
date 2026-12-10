// The person gives a tab of theirs to Fronde, from the popup.
import { type Gate, hostPattern } from "./gate.ts";
import type { Tabs } from "./tabs.ts";

/** The tab that the popup showed the person, with the site that it showed. */
export interface Offer {
  tab: number;
  origin: string;
}

export interface GiveDependencies {
  gate: Pick<Gate, "approve">;
  tabs: Pick<Tabs, "give">;
  /** True when the browser holds these host permissions. */
  granted(patterns: string[]): Promise<boolean>;
  /** Puts the recorder in the page. */
  inject(tab: number): void;
}

/** False when the browser gave no permission, or when the tab left the site that the person saw. */
export async function giveTab(offer: Offer, { gate, tabs, granted, inject }: GiveDependencies): Promise<boolean> {
  if (!(await granted([hostPattern(offer.origin)]))) return false;
  await gate.approve(offer.origin);
  if (!(await tabs.give(offer.tab, offer.origin))) return false;
  inject(offer.tab);
  return true;
}
