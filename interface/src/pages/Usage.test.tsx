import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ServerMsg, Window } from "../protocol/generated";
import { Session } from "../session";
import { FakeSocket } from "../test-socket";
import { Workspace } from "./Workspace";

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

  it.each(["heading", "profile"])("preserves %s focus through hello and resize without loading settings", (target) => {
    vi.useFakeTimers({ now });
    const compact = Object.assign(new EventTarget(), { matches: false });
    vi.stubGlobal("matchMedia", (query: string) => query === "(width < 48rem)" ? compact : new EventTarget());
    render(<App />);
    act(() => FakeSocket.last().open());
    const heading = screen.getByRole("heading", { name: "Limites d’utilisation" });
    const profile = screen.getByRole("link", { name: "Mon profil" });
    const focused = target === "profile" ? profile : heading;
    expect(document.activeElement).toBe(heading);
    focused.focus();
    const nav = () => screen.queryByRole("navigation", { name: "Réglages" });
    expect(screen.getByRole("dialog", { name: "Limites d’utilisation" }).contains(heading)).toBe(true);
    expect(nav()).toBeNull();
    receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false });
    expect(nav()).toBeNull();
    expect(document.activeElement).toBe(focused);
    const resize = (matches: boolean) => act(() => {
      compact.matches = matches;
      compact.dispatchEvent(new Event("change"));
    });
    resize(true);
    expect(nav()).toBeNull();
    expect(screen.getByRole("link", { name: "Mon profil" })).toBe(profile);
    expect(profile.getAttribute("href")).toBe("/settings");
    expect(document.activeElement).toBe(focused);
    resize(false);
    expect(nav()).toBeNull();
    expect(document.activeElement).toBe(focused);
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it.each([
    ["fr", /changement.*retard/i, /après.*Linux.*confinement/i, /ne relève pas les quotas/i, /coûts.*jetons/i],
    ["en", /limit changes.*lag/i, /after.*Linux.*confinement/i, /does not collect quotas/i, /costs.*token counts/i],
  ] as const)("reports the source once per configured provider, not per account or conversation (%s)",
    (language, claude, codex, unsupported, scope) => {
      vi.useFakeTimers({ now });
      localStorage.setItem("fronde.ui.language", language);
      render(<App />);
      act(() => FakeSocket.last().open());
      const accounts = ["claude", "codex", "codex", "agy", "opencode", "codex-alt"].map((provider, i) =>
        ({ account: `work${i}`, provider, running: 0, idle: 0, queued: 0 }));
      receive({ type: "usage", reserve: 30, accounts, usage: [] });
      const group = (name: string) => within(screen.getByRole("region", { name }));
      expect(group("Claude").getByText(claude)).toBeTruthy();
      expect(group("Codex").getByText(codex)).toBeTruthy();
      expect(group("Antigravity").getByText(unsupported)).toBeTruthy();
      expect(group("OpenCode").getByText(unsupported)).toBeTruthy();
      expect(group("codex-alt").queryByText(codex)).toBeNull();
      expect(screen.getByText(scope)).toBeTruthy();
      expect(screen.queryByRole("meter")).toBeNull();
      act(() => FakeSocket.last().drop(1006));
      expect(screen.queryByText(claude)).toBeNull();
      expect(screen.queryByText(codex)).toBeNull();
      expect(fetch).not.toHaveBeenCalled();
      expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    },
  );

  it.each([
    ["fr", "Abonnements", "Limites d’utilisation", /alerte.*montant non communiqué/i, /en cours d’utilisation/i],
    ["en", "Subscriptions", "Usage limits", /warning.*amount not reported/i, /in use/i],
  ] as const)("never turns an extra warning into a confirmed charge in either detail view (%s)",
    (language, subscriptions, limits, warning, active) => {
      vi.useFakeTimers({ now });
      localStorage.setItem("fronde.ui.language", language);
      history.pushState(null, "", "/");
      render(<App />);
      act(() => FakeSocket.last().open());
      const report = (extra: Window) => ({
        type: "usage", reserve: 30,
        accounts: [{ account: "work", provider: "claude", running: 0, idle: 0, queued: 0 }],
        usage: [{ account: "work", known_since: at, windows: [extra] }],
      } satisfies ServerMsg);
      const extra: Window = { kind: "extra", status: "warning", as_of: at };
      receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false }, report(extra));
      fireEvent.click(screen.getByRole("button", { name: subscriptions }));
      fireEvent.click(screen.getByRole("button", { name: "Claude · work" }));
      expect(screen.getByRole("listitem").textContent).toMatch(warning);
      expect(screen.getByRole("listitem").textContent).not.toMatch(active);
      expect(screen.queryByRole("meter")).toBeNull();
      fireEvent.click(screen.getByRole("link", { name: limits }));
      receive(report({ ...extra, used: 0.42, resets_at: reset }));
      const limitsDialog = within(screen.getByRole("dialog", { name: limits }));
      expect(document.querySelector(".workspace-frame")?.hasAttribute("inert")).toBe(true);
      expect(limitsDialog.getByRole("listitem").textContent).toMatch(warning);
      expect(limitsDialog.getByRole("listitem").textContent).not.toMatch(active);
      expect(limitsDialog.getByRole("meter").getAttribute("value")).toBe("42");
      expect(limitsDialog.getByText(/en pause|paused/)).toBeTruthy();
      act(() => vi.advanceTimersByTime(960));
      expect(limitsDialog.getByRole("listitem").textContent).not.toMatch(warning);
      expect(limitsDialog.queryByRole("meter")).toBeNull();
      expect(limitsDialog.queryByText(/en pause|paused/)).toBeNull();
      expect(fetch).not.toHaveBeenCalled();
      expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    },
  );

  it.each([
    ["fr", /relevé partiel/i, /aucun pourcentage.*périodes en cours/i, "0 % utilisé", "< 1 % utilisé"],
    ["en", /partial reading/i, /no percentage.*current windows/i, "0% used", "<1% used"],
  ] as const)("counts only dated 5 h and weekly percentages and separates an explicit zero from a fraction (%s)",
    (language, partial, missing, zero, fraction) => {
      vi.useFakeTimers({ now });
      localStorage.setItem("fronde.ui.language", language);
      render(<App />);
      act(() => FakeSocket.last().open());
      const session: Window = { kind: "session", used: 0, as_of: at, resets_at: reset };
      const weekly: Window = { kind: "weekly", used: 0.004, as_of: at, resets_at: reset };
      receive(frame(session, weekly));
      const work = within(screen.getByRole("article", { name: "work" }));
      expect(work.getByRole("meter", { name: /5 h/ }).getAttribute("aria-valuetext")).toBe(zero);
      const week = work.getByRole("meter", { name: /week|semaine/i });
      expect(week.getAttribute("aria-valuetext")).toBe(fraction);
      expect(week.getAttribute("value")).toBe("0.4");
      expect(work.getByText(fraction)).toBeTruthy();
      expect(work.queryByText(partial)).toBeNull();
      expect(work.queryByText(missing)).toBeNull();
      receive(frame(session, { ...weekly, resets_at: undefined }, { ...weekly, kind: "weekly_model:opus" }));
      expect(work.getByText(partial)).toBeTruthy();
      expect(work.getByText(/historique|historical/i)).toBeTruthy();
      receive(frame(session, { ...weekly, used: undefined, status: "allowed" }));
      expect(work.getByText(partial)).toBeTruthy();
      expect(work.getByText(zero)).toBeTruthy();
      act(() => vi.advanceTimersByTime(940));
      expect(work.getByText(missing)).toBeTruthy();
      expect(work.queryByText(partial)).toBeNull();
      expect(work.queryByRole("meter")).toBeNull();
      expect(fetch).not.toHaveBeenCalled();
      expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    },
  );

  it("withdraws the last reading even if the sign-in redirect stalls", () => {
    vi.useFakeTimers({ now });
    const onSignedOut = vi.fn();
    const session = new Session({ thread: 1, url: "ws://node/ws", onSignedOut, onCreated: vi.fn() });
    const stop = session.start();
    try {
      render(<Workspace place={{ view: "usage" }} session={session} />);
      act(() => FakeSocket.last().open());
      receive(
        { type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false },
        frame({ kind: "session", used: 0.72, as_of: at, resets_at: reset }),
      );
      expect(screen.getByRole("meter", { name: /work.*5 h/ })).toBeTruthy();
      act(() => FakeSocket.last().drop(4401));
      expect(onSignedOut).toHaveBeenCalledOnce();
      expect(screen.queryByRole("meter")).toBeNull();
      expect(document.body.innerHTML).not.toMatch(/work|home|72 %/);
      expect(screen.getByRole("heading", { name: "Limites d’utilisation" })).toBeTruthy();
      expect(screen.queryByRole("textbox")).toBeNull();
      act(() => vi.advanceTimersByTime(5_000));
      expect(FakeSocket.all).toHaveLength(1);
      expect(fetch).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it("keeps live counts with their account even before the first quota reading", () => {
    vi.useFakeTimers({ now });
    render(<App />);
    const socket = FakeSocket.last();
    act(() => socket.open());
    const work = { account: "work", provider: "codex", running: 1, idle: 2, queued: 3 };
    const home = { account: "home", provider: "codex", running: 0, idle: 0, queued: 0 };
    const snapshot = { type: "usage", reserve: 30, usage: [], accounts: [work, home] } satisfies ServerMsg;
    receive(snapshot);
    const card = (name: string) => within(screen.getByRole("article", { name }));
    expect(card("work").getByText("1 en cours, 2 au repos, 3 en attente")).toBeTruthy();
    expect(card("work").getByText("Aucun relevé disponible.")).toBeTruthy();
    expect(card("home").getByText("0 en cours, 0 au repos, 0 en attente")).toBeTruthy();
    expect(screen.queryByRole("meter")).toBeNull();
    receive({ ...snapshot, accounts: [home, { ...work, running: 4, queued: 0 }] });
    expect(card("work").getByText("4 en cours, 2 au repos, 0 en attente")).toBeTruthy();
    expect(screen.queryByText(/3 en attente/)).toBeNull();
    receive({ ...snapshot, accounts: [home, { ...work, idle: -1 }] });
    expect(card("work").queryByText(/au repos/)).toBeNull();
    expect(card("home").getByText("0 en cours, 0 au repos, 0 en attente")).toBeTruthy();
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    expect(fetch).not.toHaveBeenCalled();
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
    expect(within(screen.getByRole("article", { name: "work" })).getByText("1 running, 0 idle, 0 queued")).toBeTruthy();
    expect(within(screen.getByRole("article", { name: "home" })).getByText(/no readings/i)).toBeTruthy();
    expect(screen.getByText(/5 h.*no reading/i)).toBeTruthy();
    act(() => a.drop(1006));
    expect(screen.getByRole("status").textContent).toBe("Reconnecting…");
    expect(screen.queryByText(/queued/)).toBeNull();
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
    expect(screen.queryByRole("meter")).toBeNull();
    expect(screen.getByRole("status").textContent).toMatch(/could not be matched/i);
    expect(document.body.innerHTML).not.toMatch(/codex|60%/i);
    expect(screen.queryByText("work")).toBeNull();
    receive(frame({ kind: "session", used: 0.24, as_of: at }));
    expect(screen.getByRole("meter", { name: /Codex.*work.*5 h/ }).getAttribute("value")).toBe("24");
    expect(screen.getByText(/Historical reading/)).toBeTruthy();
    receive({ type: "usage", reserve: 30, accounts: [], usage: [] });
    expect(screen.getByRole("status").textContent).toMatch(/no accounts/i);
    expect(screen.queryByRole("meter")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    for (const socket of [a, b]) expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("never picks a quota from socket order, a different provider or a previous connection", () => {
    vi.useFakeTimers({ now });
    localStorage.setItem("fronde.ui.language", "en");
    history.pushState(null, "", "/");
    render(<App />);
    const first = FakeSocket.last();
    act(() => first.open());
    const hello = { type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false } as const;
    const accounts = ["work", "home"].map(account => ({ account, provider: "codex", running: 0, idle: 0, queued: 0 }));
    const readings = [0.25, 0.91].map((used, index) => ({
      account: accounts[index]!.account, known_since: at, windows: [{ kind: "weekly" as const, used, as_of: at, resets_at: reset }],
    }));
    const snapshot = { type: "usage", reserve: 30, usage: readings, accounts } as const;
    receive(hello, snapshot);
    const button = () => screen.getByRole("button", { name: "Subscriptions" });
    expect(button().textContent).toBe("Subscriptions");
    fireEvent.click(button());
    expect(document.body.innerHTML).not.toMatch(/25%|91%/);
    fireEvent.click(screen.getByRole("button", { name: "Codex · home" }));
    const selected = () => screen.getByRole("meter", { name: "Codex · home · Week" });
    for (const update of [
      { ...snapshot, usage: [...readings].reverse() },
      { ...snapshot, accounts: [...accounts].reverse() },
    ]) {
      receive(update);
      expect(selected().getAttribute("aria-valuetext")).toBe("91% used");
      expect(screen.getAllByRole("meter")).toHaveLength(1);
      expect(document.body.innerHTML).not.toContain("25%");
      expect(button().textContent).toBe("Subscriptions");
    }
    receive({ ...snapshot, accounts: [{ ...accounts[1]!, provider: "claude" }] });
    expect(screen.getByRole("button", { name: "Claude · home" }).getAttribute("aria-expanded")).toBe("false");
    expect(document.body.innerHTML).not.toMatch(/25%|91%/);
    receive(snapshot);
    expect(screen.queryByRole("meter")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Codex · home" }));
    expect(selected()).toBeTruthy();
    act(() => first.drop(1006));
    expect(screen.queryByRole("meter")).toBeNull();
    expect(screen.queryByRole("button", { name: "Subscriptions" })).toBeNull();
    act(() => vi.advanceTimersByTime(1_000));
    const second = FakeSocket.last();
    act(() => second.open());
    receive(hello, { ...snapshot, usage: [] });
    act(() => { first.receive(snapshot); vi.advanceTimersByTime(20); });
    fireEvent.click(button());
    fireEvent.click(screen.getByRole("button", { name: "Codex · home" }));
    expect(screen.getByText("No readings available.")).toBeTruthy();
    expect(document.body.innerHTML).not.toMatch(/25%|91%/);
    expect(fetch).not.toHaveBeenCalled();
    for (const socket of [first, second]) expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it("previews the next observed reset in the collapsed subscription, not its percentage or its background pause", () => {
    vi.useFakeTimers({ now });
    localStorage.setItem("fronde.ui.language", "en");
    history.pushState(null, "", "/");
    render(<App />);
    const socket = FakeSocket.last();
    act(() => socket.open());
    const later = "2026-11-18T10:00:00.000Z";
    receive(
      { type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false },
      frame(
        { kind: "weekly", used: 0.9, as_of: at, resets_at: later },
        { kind: "session", used: 0.2, as_of: at, resets_at: reset },
      ),
    );
    fireEvent.click(screen.getByRole("button", { name: "Subscriptions" }));
    const panel = screen.getByRole("group", { name: "Subscription usage" });
    const next = () => within(panel).getByText("Next known reset").querySelector("time")!;
    const short = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });
    expect(next().dateTime).toBe(reset);
    expect(next().textContent).toBe(short.format(new Date("2026-11-17T12:01:00Z")));
    expect(panel.textContent).not.toMatch(/%|paused/);
    const work = within(panel).getByRole("button", { name: "Codex · work", description: /Next known reset/ });
    expect(within(panel).getByRole("button", { name: "Codex · home", description: "" })).toBeTruthy();
    fireEvent.click(work);
    expect(next().closest("li")?.textContent).toContain("5 h");
    expect(within(panel).getByText(/Background work paused/).textContent).toContain(short.format(new Date(later)));
    fireEvent.click(work);
    act(() => vi.advanceTimersByTime(979));
    expect(next().dateTime).toBe(reset);
    act(() => vi.advanceTimersByTime(1));
    expect(next().dateTime).toBe(later);
    expect(panel.textContent).not.toMatch(/%|paused/);
    expect(fetch).not.toHaveBeenCalled();
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("withdraws a collapsed reset preview for missing, expired or unobserved readings", () => {
    vi.useFakeTimers({ now });
    history.pushState(null, "", "/");
    render(<App />);
    act(() => FakeSocket.last().open());
    const session: Window = { kind: "session", as_of: at, resets_at: reset };
    receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false }, frame(session));
    fireEvent.click(screen.getByRole("button", { name: "Abonnements" }));
    const label = "Prochaine réinitialisation connue le";
    expect(screen.getByText(label).querySelector("time")?.dateTime).toBe(reset);
    receive(frame(
      { ...session, reset_since_reading: true },
      { kind: "weekly", used: 0.5, as_of: at },
      { kind: "extra", as_of: "invalid", resets_at: reset },
      { kind: "weekly_model:opus", as_of: "2026-11-17T12:00:00.250Z", resets_at: reset },
    ));
    expect(screen.queryByText(label)).toBeNull();
    act(() => vi.advanceTimersByTime(210));
    expect(screen.getByText(label).querySelector("time")?.dateTime).toBe(reset);
    act(() => vi.advanceTimersByTime(750));
    expect(screen.queryByText(label)).toBeNull();
    expect(screen.getByRole("button", { name: "Codex · work", description: "" })).toBeTruthy();
  });

  it("closes without Escape and never reopens itself when accounts reappear", () => {
    vi.useFakeTimers({ now });
    history.pushState(null, "", "/");
    render(<App />);
    act(() => FakeSocket.last().open());
    const snapshot = frame({ kind: "session", used: 0.72, as_of: at, resets_at: reset });
    receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false }, snapshot);
    const button = screen.getByRole("button", { name: "Abonnements" });
    fireEvent.click(button);
    fireEvent.click(screen.getByRole("button", { name: "Codex · work" }));
    expect(screen.getByRole("meter")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Fermer le panneau" }));
    act(() => vi.advanceTimersByTime(1));
    expect(document.activeElement).toBe(button);
    expect(screen.queryByRole("meter")).toBeNull();
    fireEvent.click(button);
    expect(screen.getByRole("button", { name: "Codex · work" }).getAttribute("aria-expanded")).toBe("false");
    receive({ type: "usage", reserve: 30, accounts: [], usage: [] });
    receive(snapshot);
    expect(screen.getByRole("button", { name: "Abonnements" }).getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("group", { name: "Utilisation des abonnements" })).toBeNull();
  });

  it("expires the open panel, labels history, and opens the comparison without fetching or sending", async () => {
    vi.useFakeTimers({ now });
    localStorage.setItem("fronde.ui.language", "en");
    history.pushState(null, "", "/");
    render(<App />);
    const socket = FakeSocket.last();
    act(() => socket.open());
    receive(
      { type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false },
      frame(
        { kind: "session", used: 0.82, status: "rejected", as_of: at, resets_at: reset },
        { kind: "weekly", used: 0, as_of: at },
        { kind: "extra", used: 0.67, as_of: at, reset_since_reading: true },
        { kind: "other:beta", used: -1, as_of: at },
      ),
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), { target: { value: "private draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Subscriptions" }));
    fireEvent.click(screen.getByRole("button", { name: "Codex · work" }));
    const panel = screen.getByRole("group", { name: "Subscription usage" });
    expect(panel.textContent).toContain("This node");
    expect(panel.textContent).toContain("82% used");
    expect(panel.textContent).toContain("Limit reached");
    expect(panel.textContent).toContain("Historical reading");
    expect(panel.textContent).toContain("0% used");
    expect(panel.textContent).not.toMatch(/67%|abonnements|en attente|utilisé|relevé|semaine/i);
    expect(within(panel).getAllByRole("meter")).toHaveLength(2);
    act(() => vi.advanceTimersByTime(980));
    expect(panel.textContent).not.toMatch(/82%|Limit reached|Background work paused/);
    expect(within(panel).getAllByText(/Reset since reading/)).toHaveLength(2);
    expect(within(panel).getAllByRole("meter")).toHaveLength(1);
    fireEvent.click(within(panel).getByRole("link", { name: "Usage limits" }));
    expect(location.pathname + location.search).toBe(path);
    expect(screen.getAllByRole("meter")).toHaveLength(1);
    vi.useRealTimers();
    fireEvent.click(screen.getByRole("link", { name: "Back to conversation" }));
    await waitFor(() => expect(location.pathname + location.search).toBe("/"));
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("private draft");
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    expect(fetch).not.toHaveBeenCalled();
  });

  it("keeps a longer background pause visible after an earlier window resets", () => {
    vi.useFakeTimers({ now });
    localStorage.setItem("fronde.ui.language", "en");
    render(<App />);
    act(() => FakeSocket.last().open());
    const later = "2026-11-18T10:00:00.000Z";
    const weekly: Window = { kind: "weekly", used: 0.7, as_of: at, resets_at: later };
    const session: Window = { kind: "session", used: 1, as_of: at, resets_at: reset };
    receive(frame(weekly, session));
    const work = within(screen.getByRole("article", { name: "work" }));
    const paused = () => work.getByText(/Background work paused until at least/);
    const next = () => work.getByText("Next known reset").querySelector("time")?.dateTime;
    const date = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" });
    expect(next()).toBe(reset);
    expect(paused().textContent).toContain(date.format(new Date(later)));
    expect(within(screen.getByRole("article", { name: "home" })).queryByText(/reserve/i)).toBeNull();
    act(() => vi.advanceTimersByTime(980));
    expect(next()).toBe(later);
    expect(paused().textContent).toContain(date.format(new Date(later)));
    receive(frame({ ...weekly, used: 0.6 }, { ...session, used: 0.1, resets_at: later }));
    expect(work.getByText(/Near the reserve threshold/)).toBeTruthy();
    receive(frame({ ...weekly, resets_at: undefined }, session));
    expect(work.queryByText("Next known reset")).toBeNull();
    expect(work.getByText(/background work paused.*reset time not reported/i)).toBeTruthy();
    receive(frame({ ...weekly, used: 0.69, resets_at: undefined }, session));
    expect(work.queryByText(/reserve|paused|ready/i)).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toHaveLength(1);
  });

  it("marks the next reset per account only once the window has been observed", () => {
    vi.useFakeTimers({ now });
    render(<App />);
    act(() => FakeSocket.last().open());
    const later = "2026-11-18T10:00:00.000Z";
    const work: Window[] = [
      { kind: "extra", as_of: at, resets_at: reset, reset_since_reading: true },
      { kind: "other:beta", used: 0.1, as_of: "invalid", resets_at: reset },
      { kind: "session", used: 0, as_of: "2026-11-17T12:00:00.250Z", resets_at: reset },
      { kind: "weekly", status: "allowed", as_of: at, resets_at: later },
    ];
    receive({
      type: "usage", reserve: 30,
      accounts: ["home", "work"].map((account) => ({ account, provider: "codex", running: 0, idle: 0, queued: 0 })),
      usage: [
        { account: "work", known_since: at, windows: work },
        { account: "home", known_since: at, windows: [{ kind: "session", used: 0.2, as_of: at, resets_at: reset }] },
      ],
    });
    const next = (name: string) => within(screen.getByRole("article", { name }))
      .getByText("Prochaine réinitialisation connue le").querySelector("time")?.dateTime;
    expect(next("work")).toBe(later);
    expect(next("home")).toBe(reset);
    act(() => vi.advanceTimersByTime(230));
    expect(next("work")).toBe(reset);
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toHaveLength(1);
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
    expect(within(article).getByText(/Tâches de fond en pause au moins/)).toBeTruthy();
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
    expect(within(article).queryByText(/réserve|en pause/i)).toBeNull();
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

  it("withholds the reset in both detail views until the same window's observation time", () => {
    vi.useFakeTimers({ now });
    history.pushState(null, "", "/");
    render(<App />);
    act(() => FakeSocket.last().open());
    const observed = "2026-11-17T12:00:00.250Z";
    const work: Window = { kind: "session", used: 0.32, as_of: observed, resets_at: reset };
    receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false }, frame(work));
    fireEvent.click(screen.getByRole("button", { name: "Abonnements" }));
    const account = screen.getByRole("button", { name: "Codex · work", description: "" });
    fireEvent.click(account);
    const pending = (row: HTMLElement) => {
      expect(row.querySelector("time")).toBeNull();
      expect(within(row).getByText("Réinitialisation inconnue")).toBeTruthy();
      expect(within(row).queryByRole("meter")).toBeNull();
    };
    pending(screen.getByRole("listitem"));
    fireEvent.click(screen.getByRole("link", { name: "Limites d’utilisation" }));
    const row = within(screen.getByRole("article", { name: "work" })).getByRole("listitem");
    act(() => vi.advanceTimersByTime(229));
    pending(row);
    act(() => vi.advanceTimersByTime(1));
    expect(row.querySelector(`time[datetime="${reset}"]`)).toBeTruthy();
    expect(within(row).getByRole("meter").getAttribute("value")).toBe("32");
    act(() => vi.advanceTimersByTime(750));
    expect(within(row).getByText(/Réinitialisé depuis le relevé/)).toBeTruthy();
    expect(within(row).queryByRole("meter")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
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
      expect(screen.queryByRole("navigation", { name: "Réglages" })).toBeNull();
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
