import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Window } from "../protocol/generated";
import { FakeSocket } from "../test-socket";

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  localStorage.clear();
});

it.each([
  ["fr", "Abonnements", "Limites d’utilisation", /tâches de fond en pause sur ce compte.*réinitialisation non communiquée/i, /alerte.*montant non communiqué/i],
  ["en", "Subscriptions", "Usage limits", /background work paused on this account.*reset time not reported/i, /warning.*amount not reported/i],
] as const)("shows a pause of unknown duration only on the affected account (%s)", (language, subscriptions, limits, paused, warning) => {
  const at = "2026-11-17T10:00:00Z";
  vi.useFakeTimers({ now: Date.parse(at) + 60_000 });
  localStorage.setItem("fronde.ui.language", language);
  history.pushState(null, "", "/");
  vi.stubGlobal("fetch", vi.fn(async () => new Response(null, { status: 503 })));
  FakeSocket.install();
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false });
  });
  const accounts = ["work", "home"].map(account => ({ account, provider: "claude", running: 0, idle: 0, queued: 0 }));
  const weekly: Window = { kind: "weekly", used: 0.7, as_of: at };
  const extra: Window = { kind: "extra", status: "warning", as_of: at };
  const report = (window: Window, reserve = 30) => act(() => {
    socket.receive({ type: "usage", reserve, accounts, usage: [{ account: "work", known_since: at, windows: [window] }] });
    vi.advanceTimersByTime(20);
  });
  report(weekly);
  fireEvent.click(screen.getByRole("button", { name: subscriptions }));
  fireEvent.click(screen.getByRole("button", { name: "Claude · work" }));
  expect(screen.getByText(paused).textContent).not.toMatch(/alerte|warning/i);
  expect(screen.getByText(/historique|historical/i)).toBeTruthy();
  expect(screen.getByRole("meter").getAttribute("value")).toBe("70");
  report({ ...weekly, used: 0.69 });
  expect(screen.queryByText(paused)).toBeNull();
  report(extra);
  expect(screen.getByText(paused)).toBeTruthy();
  fireEvent.click(screen.getByRole("link", { name: limits }));
  const work = within(screen.getByRole("article", { name: "work" }));
  const home = within(screen.getByRole("article", { name: "home" }));
  const notice = work.getByText(paused);
  expect(home.queryByText(paused)).toBeNull();
  expect(work.getByText(warning)).toBeTruthy();
  expect(work.queryByRole("meter")).toBeNull();
  expect(notice.textContent).not.toMatch(/[0-9%$€]/);
  expect(notice.querySelector("time")).toBeNull();

  report(extra, 0);
  expect(work.queryByText(paused)).toBeNull();
  report({ ...extra, reset_since_reading: true });
  expect(work.queryByText(paused)).toBeNull();
  expect(work.queryByText(warning)).toBeNull();
  report({ kind: "session", status: "rejected", as_of: at });
  expect(work.getByText(paused).textContent).not.toMatch(/alerte|warning|[0-9%$€]/i);
  expect(work.queryByRole("meter")).toBeNull();
  expect(home.queryByText(paused)).toBeNull();
  expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  expect(fetch).not.toHaveBeenCalled();
});
