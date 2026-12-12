import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ServerMsg, Window } from "../protocol/generated";
import { FakeSocket } from "../test-socket";

const now = Date.parse("2026-11-17T12:00:00Z");
const path = "/settings?section=usage";
const at = "2026-11-17T10:00:00.000Z";
const reset = "2026-11-17T12:00:01.000Z";
const frame = (...windows: Window[]): ServerMsg => ({
  type: "usage", reserve: 30,
  accounts: [
    { account: "work", provider: "codex", running: 1, idle: 0, queued: 0 },
    { account: "home", provider: "codex", running: 0, idle: 0, queued: 0 },
  ],
  usage: [{ account: "work", known_since: "2026-11-17T11:59:00Z", windows }],
});

function receive(...messages: ServerMsg[]) {
  act(() => {
    for (const message of messages) FakeSocket.last().receive(message);
    vi.advanceTimersByTime(20);
  });
}

describe("usage limits", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 503 })));
    history.pushState(null, "", path);
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("uses only the current socket, distinguishing no snapshot, empty snapshot and reconnect", () => {
    vi.useFakeTimers({ now });
    localStorage.setItem("fronde.ui.language", "en");
    render(<App />);
    expect(screen.getByRole("heading", { name: "Usage limits" })).toBeTruthy();
    expect(screen.getByText("This node")).toBeTruthy();
    expect(screen.getByRole("status").textContent).toBe("Connecting…");
    const a = FakeSocket.last();
    act(() => a.open());
    expect(screen.getByRole("status").textContent).toMatch(/no usage snapshot/i);
    receive(frame({ kind: "weekly", used: 0, as_of: at, resets_at: reset }));
    const meter = screen.getByRole("meter", { name: /Codex.*work.*Week/ });
    expect(meter.tagName).toBe("METER");
    expect(meter.getAttribute("value")).toBe("0");
    expect(meter.getAttribute("aria-valuetext")).toBe("0% used");
    expect(screen.getByText("0% used")).toBeTruthy();
    expect(within(screen.getByRole("article", { name: "home" })).getByText(/no readings/i)).toBeTruthy();
    expect(screen.getByText(/5 h.*no reading/i)).toBeTruthy();
    act(() => a.drop(1006));
    expect(screen.getByRole("status").textContent).toBe("Reconnecting…");
    expect(screen.queryByText("work")).toBeNull();
    act(() => vi.advanceTimersByTime(1000));
    const b = FakeSocket.last();
    act(() => b.open());
    expect(screen.getByRole("status").textContent).toMatch(/no usage snapshot/i);
    receive({
      type: "usage", reserve: 30,
      usage: [{ account: "codex", known_since: at, windows: [{ kind: "session", used: 0.6, as_of: at }] }],
    });
    act(() => { a.receive(frame()); vi.advanceTimersByTime(20); });
    expect(screen.getByRole("meter", { name: /Unknown provider.*codex.*5 h/ })).toBeTruthy();
    expect(screen.queryByText("work")).toBeNull();
    expect(screen.getByText(/Historical reading/)).toBeTruthy();
    receive({ type: "usage", reserve: 30, accounts: [], usage: [] });
    expect(screen.getByRole("status").textContent).toMatch(/no accounts/i);
    expect(screen.queryByRole("meter")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    for (const socket of [a, b]) expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("dates each window in French, removes expired values on time and cleans up its clock", () => {
    vi.useFakeTimers({ now });
    const { unmount } = render(<App />);
    act(() => FakeSocket.last().open());
    const previous = "2026-11-16T08:00:00.000Z";
    const later = "2026-11-18T10:00:00.000Z";
    receive(frame(
      { kind: "session", used: 1, as_of: at, resets_at: reset, status: "rejected" },
      { kind: "weekly", used: 0.42, as_of: previous, resets_at: later },
      { kind: "weekly_model:opus", as_of: previous, status: "warning" },
      { kind: "other:beta", used: 0.7, as_of: "invalid" },
      { kind: "extra", used: 0.1, as_of: at, reset_since_reading: true },
    ));
    const article = screen.getByRole("article", { name: "work" });
    const dates = [...article.querySelectorAll("time")].map((time) => time.dateTime);
    expect(dates).toEqual([at, reset, previous, later, previous, at]);
    // The local label should never promise a reset before the exact timestamp.
    const short = new Intl.DateTimeFormat("fr", { dateStyle: "medium", timeStyle: "short" });
    expect(article.querySelector(`time[datetime="${reset}"]`)?.textContent)
      .toBe(short.format(new Date("2026-11-17T12:01:00Z")));
    expect(screen.getByText("Ce nœud")).toBeTruthy();
    expect(screen.getAllByRole("meter")).toHaveLength(2);
    expect(screen.getByText("100 % utilisés")).toBeTruthy();
    expect(screen.getByText("Limite atteinte")).toBeTruthy();
    expect(screen.getByText("semaine opus")).toBeTruthy();
    expect(screen.getByText("beta")).toBeTruthy();
    expect(screen.getByText("usage payant")).toBeTruthy();
    expect(screen.getAllByText("Utilisation inconnue").length).toBeGreaterThanOrEqual(2);
    expect(screen.queryByText(/70 %|10 %|Invalid Date|NaN|à l’instant/)).toBeNull();
    act(() => vi.advanceTimersByTime(979));
    expect(screen.getByRole("meter", { name: /work.*5 h/ })).toBeTruthy();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByText("100 % utilisés")).toBeNull();
    expect(screen.queryByText("Limite atteinte")).toBeNull();
    expect(screen.getAllByText(/depuis le relevé/)).toHaveLength(2);
    expect(article.querySelector(`time[datetime="${reset}"]`)).toBeTruthy();
    expect(screen.getByRole("meter", { name: /work.*semaine/ }).getAttribute("value")).toBe("42");
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toHaveLength(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("shows a clock-skewed reading at its observation time without waiting for another frame", () => {
    vi.useFakeTimers({ now });
    render(<App />);
    act(() => FakeSocket.last().open());
    receive(frame({ kind: "weekly", used: 0.32, as_of: "2026-11-17T12:00:00.250Z" }));
    act(() => vi.advanceTimersByTime(229)); // receive already advanced the clock by 20 ms.
    expect(screen.queryByRole("meter")).toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.getByRole("meter", { name: /work.*semaine/ }).getAttribute("value")).toBe("32");
    expect(screen.getByText(/Relevé historique/)).toBeTruthy();
    expect(vi.getTimerCount()).toBe(0);
    expect(FakeSocket.last().sent).toHaveLength(1);
    expect(fetch).not.toHaveBeenCalled();
  });

  it("rechecks on resume without a deadline and cancels a distant observation on unmount", () => {
    vi.useFakeTimers({ now });
    const { unmount } = render(<App />);
    act(() => FakeSocket.last().open());
    receive(frame({ kind: "session", used: 0.4, as_of: at }));
    expect(screen.getByRole("meter")).toBeTruthy();
    expect(vi.getTimerCount()).toBe(0);
    // A clock correction while asleep can put the same reading in the future.
    vi.setSystemTime(new Date("2026-10-01T10:00:00Z"));
    fireEvent(document, new Event("visibilitychange"));
    expect(screen.queryByRole("meter")).toBeNull();
    expect(vi.getTimerCount()).toBe(1);
    act(() => vi.advanceTimersByTime(86_400_000));
    expect(screen.queryByRole("meter")).toBeNull();
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("rechecks the clock on resume without a request or a fabricated historical reading", () => {
    vi.useFakeTimers({ now });
    render(<App />);
    act(() => FakeSocket.last().open());
    receive(frame(
      { kind: "session", used: 0.9, as_of: at, resets_at: reset },
      { kind: "weekly", used: 0.8, as_of: "2027-01-01T10:00:00Z" },
    ));
    expect(screen.getAllByRole("meter")).toHaveLength(1);
    expect(screen.queryByText(/Relevé historique/)).toBeNull();
    expect(screen.getByText("Date du relevé inconnue")).toBeTruthy();
    vi.setSystemTime(new Date(reset));
    fireEvent(document, new Event("visibilitychange"));
    expect(screen.queryByRole("meter")).toBeNull();
    expect(FakeSocket.last().sent).toHaveLength(1);
    expect(fetch).not.toHaveBeenCalled();
  });

  it.each([{ simple: true, thread: 1 }, { simple: false, thread: 7 }])(
    "keeps the active thread, draft and meter behavior (simple: $simple)", async ({ simple, thread }) => {
      vi.useFakeTimers({ now, shouldAdvanceTime: true });
      const user = userEvent.setup();
      const chat = simple ? "/" : "/t/7";
      history.pushState(null, "", chat);
      render(<App />);
      const socket = FakeSocket.last();
      act(() => socket.open());
      receive(
        { type: "hello", thread, log_id: "main", last_seq: 0, simple },
        frame({ kind: "session", used: 0.42, as_of: at }),
      );
      fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "brouillon" } });
      await user.click(screen.getByRole("link", { name: "Réglages" }));
      const link = screen.getByRole("link", { name: "Limites d’utilisation" });
      expect(link.getAttribute("href")).toBe(path);
      expect(within(screen.getByRole("navigation", { name: "Réglages" })).getAllByRole("link")).toHaveLength(3);
      link.focus();
      await user.keyboard("{Enter}");
      expect(location.pathname + location.search).toBe(path);
      expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Limites d’utilisation" }));
      expect(screen.getByRole("meter", { name: /work.*5 h/ })).toBeTruthy();
      expect(screen.queryByRole("alert")).toBeNull();
      expect(fetch).toHaveBeenCalledTimes(1); // The profile alone loaded settings.
      await user.click(screen.getByRole("link", { name: "Retour à la conversation" }));
      expect(location.pathname).toBe(chat);
      expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("brouillon");
      expect(!!screen.queryByRole("button", { name: /^Abonnements/ })).toBe(!simple);
      expect(FakeSocket.all).toEqual([socket]);
      expect(socket.sent).toEqual([{ type: "hello", thread, last_seq: 0 }]);
    },
  );
});
