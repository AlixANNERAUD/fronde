import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { Settings } from "../model/settings";
import { FakeSocket } from "../test-socket";

function node() {
  const settings: Settings = {
    accounts: [{
      name: "work", provider: "codex", default: true, signed_in: false, method: "device",
      windows: [{ kind: "weekly", used: 15, resets_at: null }],
    }],
    schedules: [],
    restart_needed: false,
    password: { change: false, reason: "Managed externally." },
  };
  const fetch = vi.fn(async (path: string) => {
    if (path === "/auth/services") return Response.json([{ name: "calendar", origins: ["https://calendar.test"] }]);
    if (path === "/auth/machines") return Response.json({ peers: [], links: [], can_open: false });
    if (path === "/auth/settings") return Response.json(settings);
    throw new Error("Unexpected request");
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

function reviewNode(initial: unknown, save = async () => true) {
  let on_rejection = initial;
  const writes: unknown[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    if (path === "/auth/settings") return Response.json({
      accounts: [], schedules: [], password: { change: false }, restart_needed: false, on_rejection,
    });
    if (path !== "/auth/settings/delegated-work" || init?.method !== "POST") throw new Error("Unexpected request");
    const body = JSON.parse(String(init.body));
    writes.push(body);
    if (!await save()) return new Response(null, { status: 503 });
    on_rejection = body.on_rejection;
    return new Response(null, { status: 204 });
  });
  return writes;
}

describe("profile preferences", () => {
  beforeEach(() => {
    FakeSocket.install();
    history.pushState(null, "", "/settings");
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("switches language in place, keeping the node's mode, connection and password restrictions", async () => {
    const fetch = node();
    render(<App />);
    const socket = FakeSocket.last();
    await act(async () => {
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });
    const picker = screen.getByRole("combobox", { name: "Langue de l’interface" });
    expect(within(picker).getAllByRole("option").map((item) => item.textContent)).toEqual([
      "Automatique", "Français", "English",
    ]);
    expect(screen.queryByText("work")).toBeNull();
    expect(screen.queryByText("Managed externally.")).toBeNull();
    const before = fetch.mock.calls.length;
    await userEvent.selectOptions(picker, "English");
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByRole("link", { name: "My profile", current: "page" })).toBeTruthy();
    expect(screen.getByText("No scheduled tasks.")).toBeTruthy();
    expect(fetch).toHaveBeenCalledTimes(before);
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    await userEvent.click(screen.getByRole("link", { name: "My connections" }));
    expect(location.pathname).toBe("/connections");
    expect(await screen.findByText("calendar")).toBeTruthy();
    expect(screen.getByText("No machines linked to this node.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add an account" })).toBeTruthy();
    expect(screen.getByText("Week 15%")).toBeTruthy();
    expect(screen.queryByText("Managed externally.")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Administration" }));
    expect(location.search).toBe("?section=administration");
    expect(await screen.findByText("Managed externally.")).toBeTruthy();
    expect(screen.getByText("System and storage")).toBeTruthy();
    expect(screen.getByText("Simple")).toBeTruthy();
    expect(screen.queryByLabelText("Current password")).toBeNull();
    expect(screen.queryByText("work")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Back to conversation" }));
    expect(screen.getByRole("link", { name: "Settings" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "New conversation" })).toBeNull();
    expect(FakeSocket.all).toEqual([socket]);
  });

  it("saves only an explicit review choice, in either language, without changing the chat connection", async () => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const writes = reviewNode("node", async () => { await pending; return true; });
    const user = userEvent.setup();
    render(<App />);
    const socket = FakeSocket.last();
    await act(async () => {
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });
    const group = await screen.findByRole("group", { name: "Si la revue rejette les modifications" });
    const current = within(group).getByRole("radio", { checked: true, name: "Suivre les règles du nœud pour réessayer" });
    current.focus();
    await user.keyboard("{ArrowDown}");
    expect(within(group).getByRole("radio", { checked: true, name: /Arrêter/ })).toBe(document.activeElement);
    expect(writes).toEqual([]);
    await user.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    const section = within(screen.getByRole("region", { name: "Delegated work" }));
    const stop = section.getByRole("radio", { checked: true, name: "Stop and return the findings to the parent" });
    const button = section.getByRole("button", { name: "Save" });
    await user.click(button);
    expect(stop.matches(":disabled")).toBe(true);
    await user.click(button);
    expect(writes).toEqual([{ on_rejection: "stop" }]);
    await act(async () => { finish(); });
    expect(section.getByRole("radio", { checked: true })).toBe(stop);
    expect(section.getByRole("status").textContent).toContain("Saved");
    await user.click(section.getByRole("radio", { name: "Use the node’s retry policy" }));
    await user.click(button);
    await waitFor(() => expect(writes).toEqual([{ on_rejection: "stop" }, { on_rejection: "node" }]));
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("shows a failed write without claiming the choice was saved", async () => {
    const writes = reviewNode("stop", async () => false);
    render(<App />);
    const section = within(await screen.findByRole("region", { name: "Travail délégué" }));
    await userEvent.click(section.getByRole("radio", { name: /Suivre/ }));
    await userEvent.click(section.getByRole("button", { name: "Enregistrer" }));
    expect((await section.findByRole("alert")).textContent).toContain("Impossible");
    expect(section.queryByRole("status")).toBeNull();
    expect(section.getByRole("radio", { name: /Arrêter/, checked: true })).toBeTruthy();
    expect(writes).toEqual([{ on_rejection: "node" }]);
  });

  it("does not mistake a failed settings reload for a bad stored preference or show a stale value", async () => {
    reviewNode("node", async () => {
      vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
      return true;
    });
    render(<App />);
    await userEvent.click(await screen.findByRole("radio", { name: /Arrêter/ }));
    await userEvent.click(screen.getByRole("button", { name: "Enregistrer" }));
    expect(await screen.findByText("Impossible de charger les réglages.")).toBeTruthy();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryByText("Choix enregistré.")).toBeNull();
  });

  it.each([undefined, null, "unsupported"])("never edits a missing or unreadable review choice: %s", async (value) => {
    const writes = reviewNode(value);
    render(<App />);
    expect(await screen.findByText("Aucune tâche planifiée.")).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
    if (value === undefined) expect(screen.queryByText("Travail délégué")).toBeNull();
    else expect(screen.getByRole("alert").textContent).toContain("indisponible");
    expect(writes).toEqual([]);
  });

  it("uses browser preference order in automatic mode, remembers an override and lets it be removed", async () => {
    node();
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["es", "en-GB", "fr"]);
    const first = render(<App />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Interface language" }), "Français");
    expect(document.documentElement.lang).toBe("fr");
    first.unmount();
    const second = render(<App />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "Automatique");
    expect(document.documentElement.lang).toBe("en");
    languages.mockReturnValue(["fr-CA"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(document.documentElement.lang).toBe("fr");
    second.unmount();
    languages.mockReturnValue(["en"]);
    history.pushState(null, "", "/sign-in?error=1");
    render(<App />);
    expect(screen.getByRole("alert").textContent).toBe("Incorrect password.");
    expect(screen.getByLabelText("Password").getAttribute("type")).toBe("password");
  });

  it("falls back to automatic for invalid storage without using it as a label", async () => {
    localStorage.setItem("fronde.ui.language", "unexpected");
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["de-DE", "zh"]);
    node();
    render(<App />);
    expect(screen.getByRole("option", { selected: true }).textContent).toBe("Automatique");
    expect(document.documentElement.lang).toBe("fr");
    expect(await screen.findByText("Aucune tâche planifiée.")).toBeTruthy();
  });

  it("still lets the user change language when storage and node settings are unavailable", async () => {
    vi.spyOn(window, "localStorage", "get").mockImplementation(() => { throw new DOMException("Blocked"); });
    vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
    render(<App />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByRole("alert").textContent).toContain("Could not load settings");
    expect(screen.getByText(/until you reload/)).toBeTruthy();
  });
});
