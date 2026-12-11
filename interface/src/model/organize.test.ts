import { describe, expect, it } from "vitest";
import { summary } from "../test-messages";
import { markRead, menuActions, snooze, snoozePresets, snoozeTime } from "./organize";

const labels = (more: Parameters<typeof summary>[3]) =>
  menuActions(summary(2, "Garage", "10:00", more)).map((action) => action.label);

/** Local time, as the page reads it. */
const local = (day: number, hour: number, minute = 0) => new Date(2026, 11, day, hour, minute);

describe("organising a thread", () => {
  it("offers what the thread's state allows", () => {
    expect(labels({})).toEqual(["Épingler", "Mettre en pause", "Régler", "Marquer non lue"]);
    expect(labels({ pinned: true, snoozed_until: "2026-12-12T09:00:00Z", unread: true })).toEqual([
      "Désépingler",
      "Reprendre",
      "Mettre en pause",
      "Régler",
    ]);
    expect(labels({ settled: true })).toEqual(["Épingler", "Mettre en pause", "Rouvrir", "Marquer non lue"]);
    expect(labels({ archived: true })).toEqual([]);
  });

  it("offers the usual times, this evening only before it", () => {
    // 11 December 2026 is a Friday.
    expect(snoozePresets(local(11, 10, 30)).map((preset) => [preset.label, preset.until])).toEqual([
      ["Dans 1 heure", local(11, 11, 30)],
      ["Ce soir (18:00)", local(11, 18)],
      ["Demain (09:00)", local(12, 9)],
      ["Lundi prochain (09:00)", local(14, 9)],
    ]);
    expect(snoozePresets(local(11, 18)).map((preset) => preset.label)).not.toContain("Ce soir (18:00)");
    // On a Monday, the next one; on a Sunday, the day after.
    expect(snoozePresets(local(14, 8)).at(-1)!.until).toEqual(local(21, 9));
    expect(snoozePresets(local(13, 8)).at(-1)!.until).toEqual(local(14, 9));
  });

  it("takes a custom time in the future, within a year", () => {
    const now = local(11, 10);
    expect(snoozeTime("2026-12-12T09:00", now)).toEqual({ until: local(12, 9) });
    expect(snoozeTime("", now)).toEqual({ error: "Choisis une date et une heure." });
    expect(snoozeTime("2026-12-11T09:00", now)).toEqual({ error: "Choisis une heure à venir." });
    expect(snoozeTime("2028-01-01T09:00", now)).toHaveProperty("error");
  });

  it("says what to send", () => {
    expect(snooze(2, new Date("2026-12-12T09:00:00Z"))).toEqual({
      type: "organize",
      thread: 2,
      change: { type: "snooze", until: "2026-12-12T09:00:00.000Z" },
    });
    expect(markRead(summary(2, "Garage"))).toBeUndefined();
    expect(markRead(summary(2, "Garage", "10:00", { unread: true }))).toEqual({
      type: "organize",
      thread: 2,
      change: { type: "mark_read" },
    });
  });
});
