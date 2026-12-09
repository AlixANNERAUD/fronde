import { describe, expect, it } from "vitest";
import type { AccountUsage, LimitStatus, Window, WindowKind } from "../protocol/generated";
import { age, level, meter, when, windowLabel } from "./usage";

/** 2026-11-17 12:00 UTC, a Tuesday. */
const NOW = Date.parse("2026-11-17T12:00:00Z");
const HOUR = 3_600_000;
const utc = () => 0;

function window(kind: WindowKind, used?: number, status?: LimitStatus, hours = 1): Window {
  return {
    kind,
    used,
    status,
    resets_at: new Date(NOW + hours * HOUR).toISOString(),
    as_of: new Date(NOW - 12 * 60_000).toISOString(),
  };
}

const reading = (...windows: Window[]): AccountUsage => ({
  account: "claude",
  known_since: new Date(NOW - 12 * 60_000).toISOString(),
  windows,
});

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

  it("shows the window nearest its line, each with its reset in the page's time", () => {
    const shown = meter(
      reading(window("weekly", 0.18, "allowed", 150), window("session", 0.42, "allowed", 4)),
      30,
      NOW,
      () => 60,
    );
    expect(shown).toMatchObject({
      pill: "5 h 42 %",
      label: "5 h : 42 % utilisé",
      level: "low",
      background: "Tâches de fond permises (réserve 30 %)",
      age: "relevé il y a 12 min",
    });
    expect(shown?.rows.map((row) => [row.name, row.used, row.level, row.status, row.reset])).toEqual([
      ["5 h", "42 % utilisé", "low", undefined, "réinitialisée à 17:00"],
      ["semaine", "18 % utilisé", "low", undefined, "réinitialisée lun. 19:00"],
    ]);
    const weekly = meter(reading(window("session", 0.42), window("weekly", 0.65)), 30, NOW, utc);
    expect([weekly?.pill, weekly?.level]).toEqual(["semaine 65 %", "near"]);
  });

  it("colours by the reserve's line", () => {
    const at = (used?: number, status?: LimitStatus) => level(window("session", used, status), 30);
    expect([at(0.59), at(0.6), at(0.7), at(0.2, "rejected"), at(undefined, "warning")]).toEqual([
      "low",
      "near",
      "paused",
      "rejected",
      "paused",
    ]);
    expect(level(window("session", 0.95), 0)).toBe("near");
    const paused = meter(
      reading(window("session", 0.72, "allowed", 4), window("weekly", 0.1, "allowed", 150)),
      30,
      NOW,
      utc,
    );
    expect(paused?.level).toBe("paused");
    expect(paused?.background).toBe("Tâches de fond en pause jusqu'à 16:00 (réserve 30 %)");
  });

  it("never shows 0 % for a window reset since its reading", () => {
    const shown = meter(reading(window("session", 0.9, "allowed", -1), window("weekly", 0.1)), 30, NOW, utc);
    expect(shown?.rows[0]).toMatchObject({
      reset: "réinitialisée depuis le relevé",
      used: "utilisation inconnue",
      level: "low",
    });
    expect(shown?.pill).toBe("semaine 10 %");
    expect(shown?.background).toBe(
      "Relevé incomplet : les compteurs quotidiens limitent les tâches de fond",
    );
  });

  it("says when the percentage is unknown, and shows no pill without a window", () => {
    const shown = meter(reading(window("session", undefined, "warning", 2), window("weekly", 0.3)), 30, NOW, utc);
    expect([shown?.pill, shown?.label, shown?.level]).toEqual([
      "5 h ?",
      "5 h : utilisation inconnue",
      "paused",
    ]);
    expect(shown?.rows[0]?.status).toBe("proche de la limite");
    expect(meter(reading(), 30, NOW, utc)).toBeUndefined();
  });

  it("reads times in the page's time", () => {
    expect(when(NOW + 3 * HOUR, NOW, utc)).toBe("15:00");
    expect(when(NOW + 3 * HOUR, NOW, () => 120)).toBe("17:00");
    expect(when(NOW + 24 * HOUR, NOW, utc)).toBe("mer. 12:00");
    expect(when(NOW + 9 * 24 * HOUR, NOW, utc)).toBe("26/11 12:00");
    // Seconds round up: a reset is never shown earlier than it is.
    expect(when(NOW + 3 * HOUR + 1000, NOW, utc)).toBe("15:01");
    const change = NOW + 2 * HOUR;
    const offset = (at: number) => (at < change ? 60 : 120);
    expect(when(NOW + 3 * HOUR, NOW, offset)).toBe("17:00");
    expect(when(NOW + HOUR, NOW, offset)).toBe("14:00");
    expect(age(NOW, NOW)).toBe("à l'instant");
    expect(age(NOW - 3 * HOUR, NOW)).toBe("il y a 3 h");
    expect(age(NOW - 48 * HOUR, NOW)).toBe("il y a 2 j");
  });
});
