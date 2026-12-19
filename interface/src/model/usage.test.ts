import { describe, expect, it } from "vitest";
import type { LimitStatus, WindowKind } from "../protocol/generated";
import { limitAt } from "./limits";
import { reserveState, windowLabel } from "./usage";

/** 2026-11-17 12:00 UTC, a Tuesday. */
const NOW = Date.parse("2026-11-17T12:00:00Z");
const HOUR = 3_600_000;

function window(kind: WindowKind, used?: number, status?: LimitStatus, hours: number | null = 1) {
  return limitAt({
    kind,
    used,
    status,
    resets_at: hours === null ? undefined : new Date(NOW + hours * HOUR).toISOString(),
    as_of: new Date(NOW - 12 * 60_000).toISOString(),
  }, NOW);
}

describe("usage meter", () => {
  it("names the windows", () => {
    expect(["session", "weekly", "weekly_model:opus", "extra", "other:x"].map((kind) => windowLabel(kind as WindowKind))).toEqual([
      "5 h",
      "semaine",
      "semaine opus",
      "usage payant",
      "x",
    ]);
  });

  it("uses whole percentages and both guarded windows for the reserve, independent of order", () => {
    const weekly = window("weekly", 0.1);
    const state = (used: number) => reserveState([weekly, window("session", used)], 30).state;
    expect([state(0.5999), state(0.6), state(0.6999), state(0.7)]).toEqual(["below", "near", "near", "paused"]);
    expect(reserveState([window("session", 0.1), window("weekly", 0.82)], 18).state).toBe("paused");
    expect(reserveState([weekly, window("session", 0.95)], 0).state).toBe("off");
  });

  it("takes the latest dated pause, including warnings without a fraction and paid extra usage", () => {
    const rejected = window("session", 0.2, "rejected", 2);
    const warning = window("weekly", undefined, "warning", 6);
    const extra = window("extra", undefined, "warning", 3);
    const model = window("weekly_model:opus", 1, "rejected", 8);
    expect(reserveState([rejected, model], 30)).toEqual({ state: "paused", until: NOW + 2 * HOUR });
    expect(reserveState([warning, rejected], 30)).toEqual({ state: "paused", until: NOW + 6 * HOUR });
    expect(reserveState([extra, rejected], 30)).toEqual({ state: "paused", until: NOW + 3 * HOUR });
    expect(reserveState([window("session", 0.2, "warning"), window("weekly", 0.1)], 30).state).toBe("below");
  });

  it("reports the node's extra-warning pause without inventing a deadline", () => {
    const extra = window("extra", undefined, "warning", null);
    const guarded = [window("weekly", 0.1), window("session", 0.1)];
    expect(reserveState([...guarded, extra], 30)).toEqual({ state: "paused" });
    const datedPause = window("session", 0.8, undefined, 2);
    for (const windows of [[datedPause, extra], [extra, datedPause]]) {
      expect(reserveState(windows, 30)).toEqual({ state: "paused" });
    }
    expect(reserveState([extra], 0).state).toBe("off");
    for (const row of [
      limitAt({ kind: "extra", status: "warning", as_of: "invalid" }, NOW),
      limitAt({ kind: "extra", status: "warning", as_of: new Date(NOW + HOUR).toISOString() }, NOW),
      limitAt({ kind: "extra", status: "warning", as_of: new Date(NOW).toISOString(), resets_at: "invalid" }, NOW),
      limitAt({ kind: "extra", status: "warning", as_of: new Date(NOW).toISOString(), reset_since_reading: true }, NOW),
    ]) expect(reserveState([row], 30).state).toBe("unknown");
  });

  it.each(["session", "weekly"] as const)("keeps a reserve pause from a %s reading with no reset", (kind) => {
    const dated = window(kind === "session" ? "weekly" : "session", 1);
    for (const row of [
      window(kind, 0.7, undefined, null),
      window(kind, 0.1, "rejected", null),
      window(kind, undefined, "warning", null),
    ]) {
      expect(reserveState([row], 30)).toEqual({ state: "paused" });
      expect(reserveState([row, dated], 30)).toEqual({ state: "paused" });
      expect(reserveState([dated, row], 30)).toEqual({ state: "paused" });
      expect(reserveState([row], 0).state).toBe("off");
    }
    for (const row of [
      window(kind, 0.6999, "warning", null),
      window(kind, 1.1, "warning", null),
      window("weekly_model:opus", 1, "rejected", null),
      limitAt({ kind, status: "rejected", as_of: "invalid" }, NOW),
      limitAt({ kind, status: "rejected", as_of: new Date(NOW + HOUR).toISOString() }, NOW),
      limitAt({ kind, used: 1, as_of: new Date(NOW).toISOString(), resets_at: "invalid" }, NOW),
      limitAt({ kind, status: "warning", as_of: new Date(NOW).toISOString(), reset_since_reading: true }, NOW),
    ]) expect(reserveState([row], 30)).toEqual({ state: "unknown" });
  });

  it("does not claim a current reserve state from history, missing data or expired windows", () => {
    const weekly = window("weekly", 0.1);
    expect(reserveState([weekly], 30).state).toBe("unknown");
    expect(reserveState([weekly, window("session", 1, "rejected", -1)], 30).state).toBe("unknown");
    expect(reserveState([weekly, window("session", 0, "allowed", null)], 30).state).toBe("unknown");
    expect(reserveState([weekly, window("session", undefined, "allowed")], 30).state).toBe("unknown");
    expect(reserveState([weekly, window("session", 0.3), window("extra", undefined, "allowed", null)], 30).state)
      .toBe("unknown");
    for (const reserve of [-1, 200, NaN, 0.3]) {
      expect(reserveState([weekly, window("session", 0.3)], reserve).state).toBe("unknown");
    }
  });
});
