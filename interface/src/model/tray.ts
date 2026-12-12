// The tray above the message box: the cards waiting for an answer, the shown thread's first,
// then the other threads that have some. Their total is what the tab's title counts.

import type { Card, ThreadId } from "../protocol/generated";
import { pinnedThenRecent, type Threads } from "./threads";

/** How many characters a card's title keeps in the tray. */
export const MAX_TRAY_TITLE = 48;

export type TrayCard = { id: number; title: string };

export type Elsewhere = { thread: ThreadId; title: string; count: number };

export type Tray = {
  /** The shown thread's open cards, oldest first. */
  here: TrayCard[];
  /** Other unarchived threads with open cards, pinned then most recent first. */
  elsewhere: Elsewhere[];
  /** A closed card or a new connection can precede the next redraw. */
  stillWaiting: (target: TrayCard | Elsewhere) => boolean;
};

/**
 * The tray of the page showing thread `shown` (`undefined`: no thread, as on the list or a new
 * thread).
 */
export function trayOf(threads: Threads, shown: ThreadId | undefined, connected: () => boolean): Tray {
  const thread = shown ?? threads.current;
  const stream = threads.listedStream(thread);
  if (stream === undefined || !connected()) return { here: [], elsewhere: [], stillWaiting: () => false };
  const requests = () => {
    const current = shown === undefined ? undefined : threads.summary(shown);
    return current && !current.archived ? threads.chat().openRequests() : [];
  };
  return {
    here: requests().map(({ id, card }) => ({ id, title: cardTitle(card) })),
    // A folded row speaks for its descendants, but each request belongs to just one thread.
    elsewhere: threads.list
      .filter((item) => item.id !== shown && !item.archived && item.open_requests > 0)
      .sort(pinnedThenRecent)
      .map(({ id, title, open_requests }) => ({ thread: id, title, count: open_requests })),
    stillWaiting(target) {
      if (!connected() || threads.listedStream(thread) !== stream) return false;
      if ("id" in target) return requests().some(({ id }) => id === target.id);
      const latest = threads.summary(target.thread);
      return !!latest && !latest.archived && latest.title === target.title && latest.open_requests === target.count;
    },
  };
}

/** How many cards wait for an answer, in all threads. */
export function trayCount(tray: Tray): number {
  return tray.elsewhere.reduce((count, thread) => count + thread.count, tray.here.length);
}

/** The tab's title: « (N) Fronde » while N cards wait for an answer. */
export function tabTitle(open: number): string {
  return open === 0 ? "Fronde" : `(${open}) Fronde`;
}

/** What `card` asks, in a line of at most `MAX_TRAY_TITLE` characters. */
export function cardTitle(card: Card): string {
  let title: string;
  if (card.kind === "permission") title = card.title;
  else if (card.kind === "secret") title = card.label;
  else {
    const [first] = card.fields;
    let label = "";
    if (first?.type === "choice") {
      label = first.header !== undefined && card.fields.length > 1 ? first.header : first.question;
    } else if (first) {
      label = first.title;
    }
    title = label.trim() === "" ? (card.message ?? "") : label;
  }
  const line = title.split(/\p{White_Space}+/u).filter(Boolean).join(" ");
  const characters = [...line];
  if (characters.length <= MAX_TRAY_TITLE) return line;
  return `${characters.slice(0, MAX_TRAY_TITLE - 1).join("").trimEnd()}…`;
}
