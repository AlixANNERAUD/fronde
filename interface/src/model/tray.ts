// The tray above the message box: the cards waiting for an answer, the shown thread's first,
// then the other threads that have some. Their total is what the tab's title counts.

import type { Card, ThreadId } from "../protocol/generated";
import type { Threads } from "./threads";

/** How many characters a card's title keeps in the tray. */
export const MAX_TRAY_TITLE = 48;

export type TrayCard = { id: number; title: string };

export type Elsewhere = { thread: ThreadId; title: string; count: number };

export type Tray = {
  /** The shown thread's open cards, oldest first. */
  here: TrayCard[];
  /** The other threads, not archived, with open cards, as the list orders them. */
  elsewhere: Elsewhere[];
};

/**
 * The tray of the page showing thread `shown` (`undefined`: no thread, as on the list or a new
 * thread).
 */
export function trayOf(threads: Threads, shown: ThreadId | undefined): Tray {
  const chat = shown === undefined ? undefined : threads.chatOf(shown);
  return {
    here: (chat?.openRequests() ?? []).map(({ id, card }) => ({ id, title: cardTitle(card) })),
    elsewhere: threads
      .rows()
      .filter(({ summary }) => summary.id !== shown && summary.open_requests > 0)
      .map(({ summary }) => ({
        thread: summary.id,
        title: summary.title,
        count: summary.open_requests,
      })),
  };
}

/** How many cards wait for an answer, in all threads. */
export function trayCount(tray: Tray): number {
  return tray.elsewhere.reduce((count, thread) => count + thread.count, tray.here.length);
}

export function trayHeading(tray: Tray): string {
  const count = trayCount(tray);
  return count === 1 ? "1 demande en attente" : `${count} demandes en attente`;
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
  if (line === "") return "Demande";
  const characters = [...line];
  if (characters.length <= MAX_TRAY_TITLE) return line;
  return `${characters.slice(0, MAX_TRAY_TITLE - 1).join("").trimEnd()}…`;
}
