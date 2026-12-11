// The thread list: the sub-agents of a thread fold behind a button, and each row shows its state.

import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ThreadSummary } from "../protocol/generated";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

describe("the thread list", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  const show = async (path: string, ...threads: ThreadSummary[]) => {
    history.pushState(null, "", path);
    render(<App />);
    await act(async () => FakeSocket.last().open());
    await act(async () => FakeSocket.last().receive(hello(1, "main", 0)));
    await receive(...threads);
  };
  const receive = (...threads: ThreadSummary[]) =>
    act(async () => {
      FakeSocket.last().receive({ type: "threads", threads });
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
  const done = (id: number, title: string, updated: string) =>
    summary(id, title, updated, { status: "done" });
  /** The accessible name of the row titled `title`. */
  const row = (title: string) => screen.getByRole("link", { name: new RegExp(`^${title}`) });

  it("shows the state of each thread on its title line, and nothing for a quiet one", async () => {
    await show(
      "/threads",
      summary(1, "Calme", "12:00"),
      summary(2, "Travaux", "11:00", { status: "running" }),
      summary(3, "Devis", "10:00", { status: "queued" }),
      summary(4, "Toiture", "09:00", { status: "failed" }),
      summary(5, "Peinture", "08:00", { status: "running", open_requests: 1 }),
      summary(6, "Parent", "07:00"),
      summary(7, "Enfant", "06:00", { parent: 6, status: "running" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Masquer les sous-agents" }));

    expect(row("Calme").textContent).not.toMatch(/En cours|En file|Échec|Attend|Nouveau|Inactive/);
    expect(screen.getByRole("link", { name: /^Travaux.*En cours/ })).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Devis.*En file/ })).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Toiture.*Échec/ })).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Peinture.*Attend ta réponse/ })).toBeTruthy();
    expect(row("Peinture").textContent).not.toMatch(/En cours/);
    expect(screen.getByRole("link", { name: /^Parent.*En cours/ })).toBeTruthy();
  });

  it("shows a new answer until the thread is opened", async () => {
    await show("/threads", done(1, "Fronde", "09:00"), done(2, "Garage", "08:00"));
    expect(screen.queryByText("Nouveau")).toBeNull();

    await receive(done(1, "Fronde", "09:00"), done(2, "Garage", "10:00"));
    expect(screen.getByRole("link", { name: /^Garage.*Nouveau/ })).toBeTruthy();

    await userEvent.click(row("Garage"));
    expect(location.pathname).toBe("/t/2");
    // Something more while it is open is seen too.
    await receive(done(1, "Fronde", "09:00"), done(2, "Garage", "11:00"));
    expect(screen.queryByText("Nouveau")).toBeNull();
    await userEvent.click(row("Fronde"));
    expect(screen.queryByText("Nouveau")).toBeNull();
  });

  it("folds the sub-agents behind a button, with their count", async () => {
    history.pushState(null, "", "/threads");
    render(<App />);
    await act(async () => FakeSocket.last().open());
    await act(async () => {
      FakeSocket.last().receive(hello(1, "main", 0));
      FakeSocket.last().receive({
        type: "threads",
        threads: [
          summary(1, "Fronde", "09:00"),
          summary(2, "Garage", "11:00"),
          summary(3, "Devis", "10:00", { parent: 2 }),
          summary(4, "Peinture", "08:00", { parent: 2 }),
        ],
      });
      await new Promise((resolve) => setTimeout(resolve, 20));
    });

    const unfold = screen.getByRole("button", { name: "Afficher les sous-agents" });
    expect(unfold.getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByRole("link", { name: /Garage.*2 sous-agents/ })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Devis/ })).toBeNull();

    await userEvent.click(unfold);
    const fold = screen.getByRole("button", { name: "Masquer les sous-agents" });
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("link", { name: /Devis/ })).toBeTruthy();
    expect(screen.queryByRole("link", { name: /2 sous-agents/ })).toBeNull();
  });

  it("organises a thread from its menu, and shows each section apart", async () => {
    await show(
      "/threads",
      summary(1, "Fronde", "12:00"),
      summary(2, "Garage", "11:00", { pinned: true }),
      summary(3, "Devis", "10:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(4, "Toiture", "09:00", { settled: true }),
    );
    expect(screen.getByText("En pause (1)")).toBeTruthy();
    expect(screen.getByText("Réglés (1)")).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Épinglée.*Garage/ })).toBeTruthy();
    expect(screen.getByRole("link", { name: /^Devis.*jusqu’au/ })).toBeTruthy();
    const sent = () => FakeSocket.last().sent.at(-1);
    const pick = async (title: string, action: string) => {
      await userEvent.click(screen.getByRole("button", { name: `Actions : ${title}` }));
      await userEvent.click(screen.getByRole("button", { name: action }));
    };

    await pick("Garage", "Désépingler");
    expect(sent()).toEqual({ type: "organize", thread: 2, change: { type: "unpin" } });
    await pick("Fronde", "Régler");
    expect(sent()).toEqual({ type: "organize", thread: 1, change: { type: "settle" } });
    await pick("Fronde", "Marquer non lue");
    expect(sent()).toEqual({ type: "organize", thread: 1, change: { type: "mark_unread" } });

    await pick("Fronde", "Mettre en pause");
    await userEvent.click(screen.getByRole("button", { name: "Demain (09:00)" }));
    expect(sent()).toMatchObject({ type: "organize", thread: 1, change: { type: "snooze" } });
    expect(screen.queryByRole("button", { name: "Demain (09:00)" })).toBeNull();
  });

  it("takes the unread mark back when the thread is opened", async () => {
    await show("/threads", summary(1, "Fronde", "12:00"), summary(2, "Garage", "11:00", { unread: true }));
    expect(screen.getByRole("link", { name: /^Garage.*Nouveau/ })).toBeTruthy();
    await userEvent.click(row("Garage"));
    expect(FakeSocket.last().sent).toContainEqual({ type: "organize", thread: 2, change: { type: "mark_read" } });
  });
});
