// The limits page shows each observation separately. The header's reserve levels and the
// account's known_since (the last change to *any* of its windows) don't date a reading.

import type { Window } from "../protocol/generated";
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
  const reset = instant(window.resets_at);
  const expired = window.reset_since_reading === true || (reset !== undefined && reset <= now);
  const valid = !expired && observed !== undefined && (window.resets_at === undefined || reset !== undefined);
  const { kind, used } = window;
  return {
    kind, observed, expired,
    // A small server clock lead must not hide a reading until the next socket frame.
    pendingObservation: at !== undefined && at > now ? at : undefined,
    // If the server's clock is ahead of ours, its reset flag still wins.
    resets: expired && reset !== undefined && reset > now ? undefined : reset,
    historical: valid && reset === undefined,
    used: valid && typeof used === "number" && used >= 0 && used <= 1 ? percent(used) : undefined,
    status: valid ? window.status : undefined,
  };
}

export type Limit = ReturnType<typeof limitAt>;
type Account = { account: string; windows: Limit[] };

/** No provider is implied by an account name, even if the name is "codex" or "claude". */
export function groupLimits({ accounts, readings }: Usage, now: number) {
  const groups = new Map<string | undefined, Account[]>();
  const byName = new Map(readings.map(({ account, windows }) => [account, windows]));
  let nextChange: number | undefined;
  function add(account: string, provider?: string) {
    const windows = (byName.get(account) ?? []).map((window) => limitAt(window, now));
    for (const { pendingObservation, resets } of windows) {
      for (const at of [pendingObservation, resets]) {
        if (at !== undefined && at > now && (nextChange === undefined || at < nextChange)) nextChange = at;
      }
    }
    const group = groups.get(provider) ?? [];
    group.push({ account, windows });
    groups.set(provider, group);
  }
  for (const { account, provider } of accounts) {
    add(account, provider);
    byName.delete(account);
  }
  for (const account of byName.keys()) add(account);
  return { groups, nextChange };
}
