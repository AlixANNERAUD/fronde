// The limits page shows each observation separately. The header's reserve levels and the
// account's known_since (the last change to *any* of its windows) don't date a reading.

import type { AccountActivity, Window } from "../protocol/generated";
import { percent, type Usage } from "./usage";

// Date.parse also accepts local dates, bare numbers and overflows like February 31.
function instant(value?: string): number | undefined {
  if (typeof value !== "string" ||
      !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)$/.test(value)) return;
  const time = Date.parse(value);
  if (!Number.isFinite(time)) return;
  const wall = value.slice(0, 19);
  if (new Date(wall + "Z").toISOString().slice(0, 19) !== wall) return;
  return time;
}

export function limitAt(window: Window, now: number) {
  const at = instant(window.as_of);
  const observed = at !== undefined && at <= now ? at : undefined;
  // A reset time belongs to this observation, not to the account in general.
  const reset = observed === undefined ? undefined : instant(window.resets_at);
  const expired = window.reset_since_reading === true || (reset !== undefined && reset <= now);
  const valid = !expired && observed !== undefined && (window.resets_at === undefined || reset !== undefined);
  const { kind, used } = window;
  const whole = valid && typeof used === "number" && used >= 0 && used <= 1 ? percent(used) : undefined;
  return {
    kind, observed, expired,
    // A small server clock lead must not hide a reading until the next socket frame.
    pendingObservation: at !== undefined && at > now ? at : undefined,
    // If the server's clock is ahead of ours, its reset flag still wins.
    resets: expired && reset !== undefined && reset > now ? undefined : reset,
    historical: valid && reset === undefined,
    used: whole,
    // A warning with no fraction has its own reserve rule. A malformed fraction is not absent.
    fractionOmitted: used === undefined,
    // Keep whole percentages for the reserve, but never display a positive fraction as zero.
    belowOne: whole === 0 && used !== undefined && used > 0 ? used * 100 : undefined,
    status: valid ? window.status : undefined,
  };
}

export type Limit = ReturnType<typeof limitAt>;
export type AccountLimits = AccountActivity & { windows: Limit[] };

/** A status or a model-specific window cannot fill in either subscription percentage. */
export function coverageGap(windows: Limit[]) {
  const reported = (kind: "session" | "weekly") =>
    windows.some((row) => row.kind === kind && row.used !== undefined && row.resets !== undefined);
  const session = reported("session");
  const weekly = reported("weekly");
  return session && weekly ? undefined : session || weekly ? "partial" : "none";
}

/** For one account, not the display clock (which also wakes for future observations). */
export function nextKnownReset(windows: Limit[]) {
  let next: number | undefined;
  for (const { observed, expired, resets } of windows) {
    if (observed === undefined || expired || resets === undefined) continue;
    if (next === undefined || resets < next) next = resets;
  }
  return next;
}

/** A duplicate is ambiguous, not an instruction to use the first or the last value. */
function unique<T>(items: T[], key: (item: T) => string) {
  const values = new Map<string, T | undefined>();
  for (const item of items) {
    const id = key(item);
    values.set(id, values.has(id) ? undefined : item);
  }
  return values;
}

/** Only an exact match in this socket snapshot identifies a configured account. */
export function groupLimits({ accounts, readings }: Usage, now: number) {
  const groups = new Map<string, AccountLimits[]>();
  const byName = unique(readings, (reading) => reading.account);
  let nextChange: number | undefined;
  for (const activity of unique(accounts, (item) => item.account).values()) {
    if (!activity?.account || !activity.provider) continue;
    const { account, provider } = activity;
    const raw = byName.get(account)?.windows ?? [];
    const windows: Limit[] = [];
    for (const window of unique(raw, (row) => row.kind).values()) {
      if (!window) continue;
      const limit = limitAt(window, now);
      windows.push(limit);
      for (const at of [limit.pendingObservation, limit.resets]) {
        if (at !== undefined && at > now && (nextChange === undefined || at < nextChange)) nextChange = at;
      }
    }
    const group = groups.get(provider) ?? [];
    group.push({ ...activity, windows });
    groups.set(provider, group);
  }
  return { groups, nextChange };
}
