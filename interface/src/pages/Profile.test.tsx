import { act, render, screen, within } from "@testing-library/react";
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
