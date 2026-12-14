// How the owner organises a thread: the messages, the menu's choices, and the times it may be
// snoozed until.

import { MAX_SNOOZE_DAYS, type ClientMsg, type Organization, type ThreadId, type ThreadSummary } from "../protocol/generated";
import type { Language } from "./language";
import { messages } from "./messages";

/** The message that applies `change` to thread `thread`. */
export function organize(thread: ThreadId, change: Organization): ClientMsg {
  return { type: "organize", thread, change };
}

/** The message that takes back `thread`'s unread mark, when the page shows it. */
export function markRead(thread: ThreadSummary): ClientMsg | undefined {
  return thread.unread ? organize(thread.id, { type: "mark_read" }) : undefined;
}

/** A change the menu applies at once, without a time to choose. */
export type MenuChange = "pin" | "unpin" | "unsnooze" | "settle" | "unsettle" | "mark_unread";

/** What the menu of a thread offers, in order; « Mettre en pause » opens the times. */
export type MenuAction =
  | { type: "change"; change: { type: MenuChange }; label: string }
  | { type: "snooze"; label: string };

/** The choices for `thread`: none for an archived one, which only comes back. */
export function menuActions(thread: ThreadSummary, language: Language = "fr"): MenuAction[] {
  if (thread.archived) return [];
  const labels = messages[language].threadMenu;
  const change = (type: MenuChange): MenuAction => ({ type: "change", change: { type }, label: labels[type] });
  return [
    thread.pinned ? change("unpin") : change("pin"),
    ...(thread.snoozed_until ? [change("unsnooze")] : []),
    { type: "snooze", label: labels.snooze },
    thread.settled ? change("unsettle") : change("settle"),
    ...(thread.unread ? [] : [change("mark_unread")]),
  ];
}

export type SnoozePreset = { key: keyof typeof messages.fr.threadMenu.presets; label: string; until: Date };

/** `days` after the day of `now`, at `hour`, in the page's time. */
function at(now: Date, days: number, hour: number): Date {
  return new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hour);
}

/** The times offered at `now`; this evening only before it. */
export function snoozePresets(now: Date, language: Language = "fr"): SnoozePreset[] {
  const labels = messages[language].threadMenu.presets;
  // The key stays the same when the language changes with a focused button.
  const preset = (key: SnoozePreset["key"], until: Date) => ({ key, label: labels[key], until });
  const evening = at(now, 0, 18);
  // The next Monday after today: getDay() counts from Sunday.
  const monday = ((8 - now.getDay()) % 7) || 7;
  return [
    preset("hour", new Date(now.getTime() + 60 * 60 * 1000)),
    ...(now < evening ? [preset("evening", evening)] : []),
    preset("tomorrow", at(now, 1, 9)),
    preset("monday", at(now, monday, 9)),
  ];
}

/** The message that snoozes `thread` until `until`. */
export function snooze(thread: ThreadId, until: Date): ClientMsg {
  return organize(thread, { type: "snooze", until: until.toISOString() });
}

/** The time a `datetime-local` field holds, or why it is not one to snooze until. */
export function snoozeTime(value: string, now: Date, language: Language = "fr"): { until: Date } | { error: string } {
  const labels = messages[language].threadMenu;
  const until = new Date(value);
  if (value === "" || Number.isNaN(until.getTime())) return { error: labels.missingDate };
  if (until <= now) return { error: labels.pastDate };
  if (until.getTime() - now.getTime() > MAX_SNOOZE_DAYS * 24 * 60 * 60 * 1000) {
    return { error: labels.distantDate };
  }
  return { until };
}
