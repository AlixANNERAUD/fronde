// The subscription meter: which window the header's pill shows and how full it is, and what its
// panel says of each window. The levels and the pause line are those of
// `fronde_protocol::usage`. Times are in milliseconds.

import type { Language } from "./language";
import { messages } from "./messages";
import type { AccountActivity, AccountUsage, Window, WindowKind } from "../protocol/generated";

/** The latest quota readings and live counts from the server. */
export type Usage = {
  /** The share of each window kept for the owner, in percent. */
  reserve: number;
  /** One reading per account, with the defaults first. */
  readings: AccountUsage[];
  /** Live counts for each configured account, independent of its quota reading. */
  accounts: AccountActivity[];
};

/** A window's short name: « 5 h », « semaine ». */
export function windowLabel(kind: WindowKind, language: Language = "fr"): string {
  const t = messages[language];
  if (kind === "session") return "5 h";
  if (kind === "weekly") return t.weekly;
  if (kind === "extra") return t.extra;
  const name = kind.slice(kind.indexOf(":") + 1);
  return kind.startsWith("weekly_model:") ? `${t.weekly} ${name}` : name;
}

/** How full a window is, from the least to the most worrying. */
export const LEVELS = ["low", "near", "paused", "rejected"] as const;
export type Level = (typeof LEVELS)[number];

export type MeterRow = {
  name: string;
  used: string;
  level: Level;
  status: string | undefined;
  reset: string | undefined;
};

export type Meter = {
  /** The pill: the window nearest its line, « 5 h 42 % ». */
  pill: string;
  level: Level;
  /** The pill in words, for a screen reader. */
  label: string;
  rows: MeterRow[];
  /** What the panel says of background work. */
  background: string;
  /** How old the reading is: « relevé il y a 12 min ». */
  age: string;
};

/** The page's offset from UTC at an instant, in minutes east: daylight saving time changes it. */
export type Offset = (at: number) => number;

/** The windows the owner's reserve guards. */
const GUARDED: WindowKind[] = ["session", "weekly"];

/** `used`, from 0 to 1, in whole percent, rounded down. The nudge keeps 0.82 at 82. */
export function percent(used: number): number {
  return Math.min(100, Math.max(0, Math.floor(used * 100 + 1e-6)));
}

/** The use background work may reach before it pauses, in percent. */
const line = (reserve: number) => 100 - Math.min(reserve, 100);

/** `window` as it stands at `now`: once its reset has passed, neither use nor status is known. */
function windowAt(window: Window, now: number): Window {
  if (window.resets_at === undefined || Date.parse(window.resets_at) > now) return window;
  return { ...window, used: undefined, status: undefined, reset_since_reading: true };
}

export function level(window: Window, reserve: number): Level {
  if (window.reset_since_reading) return "low";
  if (window.status === "rejected") return "rejected";
  const pauses = reserve > 0 && (GUARDED.includes(window.kind) || window.kind === "extra");
  // Compared in whole percent, as shown and as the server decides.
  const limit = pauses ? line(reserve) : 100;
  if (window.used !== undefined) {
    const used = percent(window.used);
    if (pauses && used >= limit) return "paused";
    return used + 10 >= limit ? "near" : "low";
  }
  if (window.status !== "warning") return "low";
  return pauses ? "paused" : "near";
}

/** The meter of `reading` at `now`; `undefined` without any window read: no pill. */
export function meter(
  reading: AccountUsage,
  reserve: number,
  now: number,
  offset: Offset,
): Meter | undefined {
  // The guarded windows first, in their order, then the others as read.
  const rank = (window: Window) => {
    const at = GUARDED.indexOf(window.kind);
    return at < 0 ? GUARDED.length : at;
  };
  const windows = reading.windows
    .map((window) => windowAt(window, now))
    .sort((a, b) => rank(a) - rank(b));
  // The pill: the guarded window nearest its line, else the first one read.
  const worry = (window: Window) => LEVELS.indexOf(level(window, reserve));
  let shown: Window | undefined;
  for (const window of windows.filter((window) => GUARDED.includes(window.kind))) {
    const ahead =
      !shown || (worry(window) - worry(shown) || (window.used ?? 0) - (shown.used ?? 0)) >= 0;
    if (ahead) shown = window;
  }
  shown ??= windows[0];
  if (!shown) return undefined;
  const name = windowLabel(shown.kind);
  const used = shown.used === undefined ? undefined : percent(shown.used);
  return {
    pill: used === undefined ? `${name} ?` : `${name} ${used} %`,
    label: used === undefined ? `${name} : utilisation inconnue` : `${name} : ${used} % utilisé`,
    level: level(shown, reserve),
    rows: windows.map((window) => ({
      name: windowLabel(window.kind),
      // A window reset since its reading has no use known: never « 0 % ».
      used:
        window.used === undefined ? "utilisation inconnue" : `${percent(window.used)} % utilisé`,
      level: level(window, reserve),
      status: statusLine(window),
      reset: window.reset_since_reading
        ? "réinitialisée depuis le relevé"
        : window.resets_at === undefined
          ? undefined
          : `réinitialisée ${on(Date.parse(window.resets_at), now, offset)}`,
    })),
    background: backgroundLine(windows, reserve, now, offset),
    age: `relevé ${age(Date.parse(reading.known_since), now)}`,
  };
}

function statusLine(window: Window): string | undefined {
  if (window.status === "rejected") return "limite atteinte";
  if (window.status !== "warning") return undefined;
  return window.kind === "extra" ? "en cours d'utilisation" : "proche de la limite";
}

/** Whether background work waits for this window, as `AccountUsage::background` decides. */
function pauses(window: Window, reserve: number): boolean {
  if (window.reset_since_reading) return false;
  if (window.kind === "extra") return window.status === "warning";
  if (!GUARDED.includes(window.kind)) return false;
  return (
    window.status === "rejected" ||
    (window.used !== undefined && percent(window.used) >= line(reserve)) ||
    (window.status === "warning" && window.used === undefined)
  );
}

/** What the panel says of background work; `windows` as they stand at `now`. */
function backgroundLine(windows: Window[], reserve: number, now: number, offset: Offset): string {
  if (reserve === 0) {
    return "Réserve désactivée : les compteurs quotidiens limitent les tâches de fond";
  }
  // The pause that lasts longest: no reset time, then the latest.
  const ends = (window: Window) =>
    window.resets_at === undefined ? Infinity : Date.parse(window.resets_at);
  const paused = windows
    .filter((window) => pauses(window, reserve))
    .sort((a, b) => ends(a) - ends(b))
    .at(-1);
  if (paused) {
    return paused.resets_at === undefined
      ? `Tâches de fond en pause (réserve ${reserve} %)`
      : `Tâches de fond en pause jusqu'à ${when(Date.parse(paused.resets_at), now, offset)} (réserve ${reserve} %)`;
  }
  const read = GUARDED.every((kind) =>
    windows.some(
      (window) => window.kind === kind && window.used !== undefined && !window.reset_since_reading,
    ),
  );
  return read
    ? `Tâches de fond permises (réserve ${reserve} %)`
    : "Relevé incomplet : les compteurs quotidiens limitent les tâches de fond";
}

const WEEKDAYS = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
const MINUTE = 60_000;
const DAY = 86_400_000;
const two = (number: number) => String(number).padStart(2, "0");

/**
 * `at` in the page's time, rounded up to the minute: « 16:40 » the same day as `now`, else
 * « lun. 09:00 » within a week, else « 24/11 09:00 ».
 */
export function when(at: number, now: number, offset: Offset): string {
  const rounded = Math.ceil(at / MINUTE) * MINUTE;
  const local = new Date(rounded + offset(rounded) * MINUTE);
  const time = `${two(local.getUTCHours())}:${two(local.getUTCMinutes())}`;
  const days = Math.floor(local.getTime() / DAY) - Math.floor((now + offset(now) * MINUTE) / DAY);
  if (days === 0) return time;
  if (days > 0 && days < 7) return `${WEEKDAYS[local.getUTCDay()]} ${time}`;
  return `${two(local.getUTCDate())}/${two(local.getUTCMonth() + 1)} ${time}`;
}

/** `when` after a verb: « à 16:40 » the same day. */
function on(at: number, now: number, offset: Offset): string {
  const text = when(at, now, offset);
  return text.includes(" ") ? text : `à ${text}`;
}

/** How long ago `since` was: « à l'instant », « il y a 12 min ». */
export function age(since: number, now: number): string {
  const minutes = Math.max(0, Math.floor((now - since) / MINUTE));
  if (minutes === 0) return "à l'instant";
  if (minutes < 60) return `il y a ${minutes} min`;
  if (minutes < 1440) return `il y a ${Math.floor(minutes / 60)} h`;
  return `il y a ${Math.floor(minutes / 1440)} j`;
}
