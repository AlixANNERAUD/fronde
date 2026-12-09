import { describe, expect, it } from "vitest";
import type { Card } from "../protocol/generated";
import { entry, hello, summary } from "../test-messages";
import { Threads } from "./threads";
import { MAX_TRAY_TITLE, tabTitle, trayCount, trayHeading, trayOf } from "./tray";

const question = (text: string): Card => ({
  kind: "form",
  fields: [
    {
      type: "choice",
      key: "q1",
      header: "Agenda",
      question: text,
      options: [{ label: "Perso" }],
      multi: false,
      other: false,
      required: true,
    },
  ],
});

describe("tray", () => {
  it("lists the shown thread's cards first, then the other threads that wait", () => {
    const threads = new Threads(2);
    threads.apply({
      type: "threads",
      threads: [
        summary(1, "Fronde", "09:01", { open_requests: 1 }),
        summary(2, "Agenda", "09:02", { open_requests: 2 }),
        summary(3, "Impôts", "09:03", { open_requests: 3 }),
        summary(4, "Vieux", "09:04", { open_requests: 1, archived: true }),
        summary(5, "Calme", "09:05"),
      ],
    });
    const secret: Card = { kind: "secret", label: "Mot de passe", reason: "Agenda." };
    const long = "Quel agenda faut-il utiliser pour les rendez-vous du garage cette semaine ?";
    for (const message of [
      hello(2, "l", 0),
      entry(1, { type: "request", id: 7, card: question("Quel   agenda ?") }),
      entry(2, { type: "request", id: 8, card: secret }),
      entry(3, { type: "request", id: 9, card: question(long) }),
      entry(4, { type: "request_closed", id: 8, outcome: { type: "declined" } }),
    ]) {
      threads.apply(message);
    }
    const tray = trayOf(threads, 2);
    expect(tray.here.map((card) => card.id)).toEqual([7, 9]);
    expect(tray.here[0]).toEqual({ id: 7, title: "Quel agenda ?" });
    expect([...(tray.here[1]?.title ?? "")]).toHaveLength(MAX_TRAY_TITLE);
    expect(tray.here[1]?.title.endsWith("…")).toBe(true);
    expect(tray.elsewhere.map((thread) => [thread.thread, thread.count])).toEqual([[3, 3], [1, 1]]);
    expect(trayCount(tray)).toBe(6);
    expect(trayHeading(tray)).toBe("6 demandes en attente");
    expect(tray.elsewhere[0]?.title).toBe("Impôts");
    const fromList = trayOf(threads, undefined);
    expect(fromList.here).toEqual([]);
    expect(fromList.elsewhere).toHaveLength(3);
    expect(trayCount(fromList)).toBe(6);
  });

  it("counts in the tab's title", () => {
    expect(trayCount(trayOf(new Threads(), 1))).toBe(0);
    expect(tabTitle(0)).toBe("Fronde");
    expect(tabTitle(3)).toBe("(3) Fronde");
    expect(trayHeading({ here: [{ id: 1, title: "x" }], elsewhere: [] })).toBe("1 demande en attente");
  });
});
