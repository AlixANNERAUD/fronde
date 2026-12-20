import { describe, expect, it } from "vitest";
import type { AccountActivity, Window } from "../protocol/generated";
import { groupLimits, limitAt } from "./limits";

const at = "2026-11-17T10:00:00Z";
const reset = "2026-11-17T12:00:00Z";
const now = Date.parse(reset);
const sample: Window = { kind: "session", used: 0.82, status: "warning", as_of: at, resets_at: reset };

const activity = (account: string, provider = "codex"): AccountActivity =>
  ({ account, provider, running: 0, idle: 0, queued: 0 });

describe("subscription limits", () => {
  it("joins only this snapshot’s exact account names and keeps accounts without readings", () => {
    const { groups } = groupLimits({
      reserve: 30,
      accounts: [activity("work", "claude"), activity("dev", "codex"), activity("home", "claude")],
      readings: [
        { account: "home", known_since: reset, windows: [sample] },
        { account: "Work", known_since: reset, windows: [{ ...sample, used: 0.4 }] },
        { account: "codex", known_since: reset, windows: [] },
      ],
    }, now - 1);
    expect([...groups.keys()]).toEqual(["claude", "codex"]);
    expect(groups.get("claude")).toMatchObject([
      { account: "work", windows: [] },
      { account: "home", windows: [{ observed: Date.parse(at), used: 82 }] },
    ]);
    expect(groups.get("codex")).toMatchObject([{ account: "dev", windows: [] }]);
  });

  it("does not grant a reading or its clock to an absent or ambiguous account", () => {
    const reading = { account: "work", known_since: at, windows: [sample] };
    const work = activity("work");
    for (const accounts of [[], [work, activity("work", "claude")], [work, work, work]]) {
      const result = groupLimits({ accounts, readings: [reading], reserve: 30 }, now - 1);
      expect(result.groups.size).toBe(0);
      expect(result.nextChange).toBeUndefined();
    }
    const other = { ...reading, windows: [{ ...sample, used: 0.18 }] };
    for (const readings of [[reading, other], [other, reading], [reading, other, reading]]) {
      const result = groupLimits({ accounts: [work], readings, reserve: 30 }, now - 1);
      expect(result.groups.get("codex")).toMatchObject([{ account: "work", windows: [] }]);
      expect(result.nextChange).toBeUndefined();
    }
  });

  it("hides conflicting windows of one kind instead of guessing a winner", () => {
    const windows = [sample, { ...sample, used: 0.52 }, { ...sample, kind: "weekly" as const }];
    const { groups } = groupLimits({
      accounts: [activity("work")], readings: [{ account: "work", known_since: at, windows }], reserve: 30,
    }, now - 1);
    expect(groups.get("codex")?.[0]?.windows.map(row => row.kind)).toEqual(["weekly"]);
  });

  it("expires each window independently at the deadline, even without another snapshot", () => {
    const later = "2026-11-18T10:00:00Z";
    const windows: Window[] = [
      { kind: "weekly", as_of: "2026-11-16T08:00:00Z", resets_at: later, used: 0 },
      sample,
    ];
    const usage = { accounts: [activity("a")], readings: [{ account: "a", known_since: reset, windows }], reserve: 30 };
    expect(groupLimits(usage, now - 1).nextChange).toBe(now);
    const { groups, nextChange } = groupLimits(usage, now);
    expect(nextChange).toBe(Date.parse(later));
    expect(groups.get("codex")?.[0]?.windows).toMatchObject([
      { observed: Date.parse("2026-11-16T08:00:00Z"), used: 0, expired: false },
      { observed: Date.parse(at), resets: now, used: undefined, status: undefined, expired: true },
    ]);
    expect(groupLimits(usage, Date.parse(later)).nextChange).toBeUndefined();
    expect(sample.used).toBe(0.82);
  });

  it("wakes for the earliest pending observation or unexpired reset across accounts", () => {
    const windows: Window[] = [
      { kind: "weekly", used: 0.1, as_of: "2026-11-17T12:00:00.250Z" },
      { kind: "extra", as_of: "invalid" },
    ];
    const usage = {
      accounts: [activity("first"), activity("second")], reserve: 30,
      readings: [
        { account: "first", known_since: at, windows },
        { account: "second", known_since: at, windows: [{ ...sample, resets_at: "2026-11-17T12:00:00.100Z" }] },
      ],
    };
    expect(groupLimits(usage, now).nextChange).toBe(now + 100);
    expect(groupLimits(usage, now + 100).nextChange).toBe(now + 250);
    expect(groupLimits(usage, now + 250).nextChange).toBeUndefined();
  });

  it("honours a server reset even when the local clock is behind or the reset time is absent", () => {
    for (const resets_at of [reset, undefined]) {
      expect(limitAt({ ...sample, resets_at, reset_since_reading: true }, now - 1))
        .toMatchObject({ expired: true, resets: undefined, used: undefined, status: undefined });
    }
  });

  it("does not infer a reset or schedule its time from an unobserved window", () => {
    const as_of = "2026-11-17T12:00:02Z";
    for (const [observation, wake] of [[as_of, now + 2_000], ["invalid", undefined]] as const) {
      for (const resets_at of [at, "2026-11-17T12:00:01Z"]) {
        const row = { ...sample, as_of: observation, resets_at };
        const usage = { accounts: [activity("work")], readings: [{ account: "work", known_since: at, windows: [row] }], reserve: 30 };
        expect(groupLimits(usage, now).nextChange).toBe(wake);
        expect(limitAt(row, now)).toMatchObject({ expired: false, resets: undefined });
        expect(limitAt({ ...row, reset_since_reading: true }, now)).toMatchObject({ expired: true, resets: undefined });
      }
    }
  });

  it("keeps a dated reading without a known reset, not a refreshed observation", () => {
    expect(limitAt({ ...sample, resets_at: undefined }, now + 90 * 86_400_000))
      .toMatchObject({ observed: Date.parse(at), resets: undefined, expired: false, used: 82 });
  });

  it.each([undefined, NaN, Infinity, -0.01, 1.01])("does not turn %s into a percentage", (used) => {
    expect(limitAt({ ...sample, used }, now - 1)).toMatchObject({ used: undefined, status: "warning" });
  });

  it.each(["not a date", "0", "2026-02-31T01:00:00Z", "2026-11-17T12:00:01Z"])(
    "does not report undated or future observations as current: %s", (as_of) => {
      expect(limitAt({ ...sample, as_of, resets_at: undefined }, now))
        .toMatchObject({ observed: undefined, used: undefined, status: undefined });
    },
  );

  it("rejects a malformed reset rather than reporting a limit as current or reset", () => {
    expect(limitAt({ ...sample, resets_at: "invalid" }, now))
      .toMatchObject({ resets: undefined, expired: false, used: undefined, status: undefined });
  });
});
