import type { Language } from "./language";
import type { Limit } from "./limits";
import { messages } from "./messages";
import type { AccountActivity, AccountUsage, WindowKind } from "../protocol/generated";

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

/** `used`, from 0 to 1, in whole percent, rounded down. The nudge keeps 0.82 at 82. */
export function percent(used: number): number {
  return Math.min(100, Math.max(0, Math.floor(used * 100 + 1e-6)));
}

type Reserve = { state: "off" | "unknown" | "below" | "near" } | { state: "paused"; until?: number };

/** Compare dated quota windows. The node also pauses on an observed extra warning
 * without a reset time; that decision is not a current percentage or a charge. */
export function reserveState(windows: Limit[], reserve: number): Reserve {
  if (!Number.isInteger(reserve) || reserve < 0 || reserve > 100) return { state: "unknown" };
  if (reserve === 0) return { state: "off" };
  const line = 100 - reserve;
  let until: number | undefined;
  let near = false;
  let incomplete = false;
  const guarded = new Set(["session", "weekly"]);
  for (const { kind, observed, resets, expired, used, status } of windows) {
    if (kind !== "session" && kind !== "weekly" && kind !== "extra") continue;
    if (expired) continue;
    if (observed !== undefined && resets === undefined && kind === "extra" && status === "warning") {
      // This pause has no known end, even if another window has a dated pause.
      return { state: "paused" };
    }
    if (observed === undefined || resets === undefined) {
      incomplete = true;
      continue;
    }
    const pauses = kind === "extra" ? status === "warning"
      : status === "rejected" || (used === undefined ? status === "warning" : used >= line);
    if (pauses) until = Math.max(until ?? resets, resets);
    if (kind !== "extra" && used !== undefined) {
      guarded.delete(kind);
      if (used + 10 >= line) near = true;
    }
  }
  if (until !== undefined) return { state: "paused", until };
  if (incomplete || guarded.size) return { state: "unknown" };
  return { state: near ? "near" : "below" };
}
