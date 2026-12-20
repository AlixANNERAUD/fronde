import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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

const threshold = { state: "threshold", rejections_per_step: 2 };

const languageKey = "fronde.ui.language";
function storageChange(key: string | null, newValue: string | null, storageArea = localStorage) {
  fireEvent(window, new StorageEvent("storage", { key, newValue, storageArea }));
}

function reviewNode(initial: unknown, save = async () => true, delegated_models?: unknown, review_policy?: unknown) {
  let on_rejection = initial;
  const writes: unknown[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    if (path === "/auth/settings") return Response.json({
      accounts: [], schedules: [], password: { change: false }, restart_needed: false, on_rejection, delegated_models, review_policy,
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
    expect(screen.getByRole("heading", { level: 1, name: "Mon profil" })).toBeTruthy();
    const picker = screen.getByRole("combobox", { name: "Langue de l’interface" });
    expect(within(picker).getAllByRole("option").map((item) => item.textContent)).toEqual([
      "Automatique", "Français", "English",
    ]);
    expect(screen.queryByText("work")).toBeNull();
    expect(screen.queryByText("Managed externally.")).toBeNull();
    const before = fetch.mock.calls.length;
    await userEvent.selectOptions(picker, "English");
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByRole("heading", { level: 1, name: "My profile" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "My profile", current: "page" })).toBeTruthy();
    expect(screen.getByText("No scheduled tasks.")).toBeTruthy();
    expect(fetch).toHaveBeenCalledTimes(before);
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    await userEvent.click(screen.getByRole("link", { name: "My connections" }));
    expect(location.pathname).toBe("/connections");
    expect(screen.getByRole("heading", { level: 1, name: "My connections" })).toBeTruthy();
    expect(await screen.findByText("calendar")).toBeTruthy();
    expect(screen.getByText("No machines linked to this node.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add an account" })).toBeTruthy();
    expect(screen.getByText("Week 15%")).toBeTruthy();
    expect(screen.queryByText("Managed externally.")).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Administration" }));
    expect(location.search).toBe("?section=administration");
    expect(screen.getByRole("heading", { level: 1, name: "Administration" })).toBeTruthy();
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

  it.each([
    ["fr", "en", "Rechercher dans les réglages", "Search settings", 4],
    ["en", "fr", "Search settings", "Rechercher dans les réglages", 5],
  ] as const)("keeps the chosen settings search target when translating %s to %s", async (from, to, startLabel, nextLabel, arrows) => {
    const fetch = node();
    const browser = vi.spyOn(navigator, "languages", "get").mockReturnValue([from]);
    const user = userEvent.setup();
    render(<App />);
    const search = screen.getByRole("combobox", { name: startLabel });
    await user.type(search, "i");
    await user.keyboard("{ArrowDown}".repeat(arrows));
    const services = screen.getByRole("option", { name: "Services", selected: true });
    const reads = fetch.mock.calls.length;
    browser.mockReturnValue([to]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });

    expect(screen.getByRole("combobox", { name: nextLabel })).toBe(search);
    expect(document.activeElement).toBe(search);
    expect(document.getElementById(search.getAttribute("aria-activedescendant")!)).toBe(services);
    expect(fetch).toHaveBeenCalledTimes(reads);
    await user.keyboard("{Enter}");
    expect(location.pathname).toBe("/connections");
    expect(document.activeElement).toBe(await screen.findByRole("heading", { name: "Services" }));
  });

  it("waits for a new choice if the selected settings result no longer matches in the new language", async () => {
    const fetch = node();
    const user = userEvent.setup();
    render(<App />);
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    await user.type(search, "i");
    await user.keyboard("{ArrowUp}");
    expect(screen.getByRole("option", { name: "Tâches planifiées", selected: true })).toBeTruthy();
    const reads = fetch.mock.calls.length;
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });

    await user.keyboard("{Enter}");
    expect(location.pathname).toBe("/settings");
    expect(document.activeElement).toBe(search);
    expect(search.hasAttribute("aria-activedescendant")).toBe(false);
    expect(within(screen.getByRole("listbox")).queryByRole("option", { selected: true })).toBeNull();
    expect(fetch).toHaveBeenCalledTimes(reads);
    await user.keyboard("{ArrowUp}{Enter}");
    expect(document.activeElement).toBe(await screen.findByRole("heading", { name: "Machines" }));
  });

  it("keeps the first settings result offered for the typed query when a translation adds an earlier match", async () => {
    node();
    const user = userEvent.setup();
    render(<App />);
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    await user.type(search, "e");
    expect(screen.getByRole("option", { name: "Mes connexions", selected: true })).toBeTruthy();
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("option", { name: "My profile" })).toBeTruthy();
    await user.keyboard("{Enter}");
    expect(location.pathname).toBe("/connections");
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "My connections" }));
  });

  it.each([false, true])("opens a different settings result under the mouse only if it moved after translation (%s)", async (moved) => {
    node();
    const user = userEvent.setup();
    render(<App />);
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    await user.type(search, "i");
    const services = screen.getByRole("option", { name: "Services" });
    const position = { clientX: 200, clientY: 251 };
    await user.pointer({ target: services, coords: position });
    expect(services.getAttribute("aria-selected")).toBe("true");
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    const accounts = screen.getByRole("option", { name: "Subscription accounts" });
    // The browser emits mouseout/over at the unchanged coordinates after reflow, not mousemove.
    fireEvent.mouseOut(services, { ...position, relatedTarget: accounts });
    fireEvent.mouseOver(accounts, { ...position, relatedTarget: services });
    expect(services.getAttribute("aria-selected")).toBe("true");
    if (moved) fireEvent.mouseMove(accounts, { ...position, clientX: 201 });
    await user.keyboard("{Enter}");
    const name = moved ? "Subscription accounts" : "Services";
    expect(document.activeElement).toBe(await screen.findByRole("heading", { name }));
  });

  it.each([false, true])("handles a delayed settings search target without intercepting Tab (%s)", async (move) => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    vi.stubGlobal("fetch", async (path: string) => {
      if (path === "/auth/services") return Response.json([]);
      if (path === "/auth/machines") return Response.json({ peers: [], links: [], can_open: false });
      if (path !== "/auth/settings") throw new Error("Unexpected request");
      await pending;
      return Response.json({ accounts: [], schedules: [], restart_needed: false, password: { change: false } });
    });
    const user = userEvent.setup();
    render(<App />);
    await act(async () => {
      const socket = FakeSocket.last();
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });
    const search = screen.getByRole("combobox", { name: "Rechercher dans les réglages" });
    await user.type(search, "abonnements");
    await user.keyboard("{Enter}");
    expect(location.pathname).toBe("/connections");
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Mes connexions" }));
    const close = screen.getByRole("link", { name: "Retour à la conversation" });
    if (move) {
      await user.tab();
      expect(document.activeElement).toBe(close);
    }
    await act(async () => finish());
    const group = await screen.findByRole("heading", { name: "Comptes des abonnements" });
    expect(document.activeElement).toBe(move ? close : group);
  });

  it("saves only an explicit review choice, in either language, without changing the chat connection", async () => {
    let finish!: () => void;
    const pending = new Promise<void>((resolve) => { finish = resolve; });
    const writes = reviewNode("node", async () => { await pending; return true; }, [], threshold);
    const user = userEvent.setup();
    render(<App />);
    const socket = FakeSocket.last();
    await act(async () => {
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });
    const group = await screen.findByRole("group", { name: "Si la revue rejette les modifications" });
    expect(screen.getByText(/2 rejets au même palier/)).toBeTruthy();
    const current = within(group).getByRole("radio", { checked: true, name: "Suivre les règles du nœud pour réessayer" });
    current.focus();
    await user.keyboard("{ArrowDown}");
    expect(within(group).getByRole("radio", { checked: true, name: /Arrêter/ })).toBe(document.activeElement);
    expect(writes).toEqual([]);
    await user.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    const section = within(screen.getByRole("region", { name: "Delegated work" }));
    const stop = section.getByRole("radio", { checked: true, name: "Stop and return the findings to the parent" });
    expect(section.getByText(/2 rejections at the same step/)).toBeTruthy();
    const saved = () => section.getByText("Saved choice").nextElementSibling?.textContent;
    expect(saved()).toBe("Follow the node’s policy");
    const button = section.getByRole("button", { name: "Save" });
    await user.click(button);
    expect(stop.matches(":disabled")).toBe(true);
    expect(saved()).toBe("Follow the node’s policy");
    await user.click(button);
    expect(writes).toEqual([{ on_rejection: "stop" }]);
    await act(async () => { finish(); });
    expect(section.getByRole("radio", { checked: true })).toBe(stop);
    expect(section.getByRole("status").textContent).toContain("Saved");
    expect(saved()).toBe("Stop at the first rejection");
    expect(section.getByText(/2 rejections at the same step/)).toBeTruthy();
    await user.click(section.getByRole("radio", { name: "Use the node’s retry policy" }));
    await user.click(button);
    await waitFor(() => expect(writes).toEqual([{ on_rejection: "stop" }, { on_rejection: "node" }]));
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it.each([
    ["delegation_disabled", /Délégation désactivée/, /Delegation is off/],
    ["review_disabled", /Revue automatique désactivée/, /Automatic review is off/],
    ["no_author_choices", /Aucun modèle configuré pour modifier/, /No model configured for edits/],
    ["no_reviewer_choices", /Aucun modèle configuré pour la revue/, /No model configured for review/],
    ["retries_disabled", /Aucune nouvelle tentative après un rejet/, /No retry after a rejection/],
  ] as const)("explains %s independently of the catalog and saved override", async (state, fr, en) => {
    const writes = reviewNode("stop", undefined, [], { state });
    render(<App />);
    const section = within(await screen.findByRole("region", { name: "Travail délégué" }));
    expect(section.getByText(fr)).toBeTruthy();
    expect(section.getByText("Choix enregistré").nextElementSibling?.textContent).toMatch(/Arrêter/);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(section.getByText(en)).toBeTruthy();
    expect(section.queryByText(/rejections at the same step/)).toBeNull();
    expect(writes).toEqual([]);
  });

  it.each([
    [1, /1 rejet au même palier/, /1 rejection at the same step/],
    [255, /255 rejets au même palier/, /255 rejections at the same step/],
  ] as const)("shows %i rejections as a threshold, not a number of retries", async (n, fr, en) => {
    reviewNode("node", undefined, undefined, { state: "threshold", rejections_per_step: n });
    render(<App />);
    expect(await screen.findByText(fr)).toBeTruthy();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(screen.getByText(en).textContent).toContain("Neither reviews nor retries are guaranteed");
  });

  it.each([
    null, "unsupported", { state: "unknown" }, { state: "threshold" }, { state: "threshold", rejections_per_step: 0 },
    { state: "threshold", rejections_per_step: 256 }, { state: "threshold", rejections_per_step: 1.5 },
    { state: "threshold", rejections_per_step: "2" }, { state: "review_disabled", rejections_per_step: 1 },
  ])("keeps the form without making claims from a malformed policy: %j", async (policy) => {
    reviewNode("node", undefined, undefined, policy);
    render(<App />);
    expect(await screen.findByRole("radio", { checked: true })).toBeTruthy();
    expect(screen.queryByText("Règles du nœud au démarrage")).toBeNull();
  });

  it("shows role matches on request without picking a model or saving the preview", async () => {
    const writes = reviewNode("node", undefined, [
      { role: "implement", provider: "opencode", model: "example/build" },
      { role: "review", provider: "codex", model: "read-only" },
    ]);
    const user = userEvent.setup();
    render(<App />);
    const summary = await screen.findByText("Modèles par rôle");
    const details = summary.closest("details")!;
    expect(details.open).toBe(false);
    const fetch = vi.spyOn(globalThis, "fetch");
    await user.click(summary);
    expect(details.open).toBe(true);
    expect(within(details).getByText("Développement").nextElementSibling?.textContent).toContain("OpenCode · example/build");
    expect(within(details).getByText("Revue").nextElementSibling?.textContent).toContain("Codex · read-only");
    expect(within(details).getByText("Recherche").nextElementSibling?.textContent).toContain("Inconnu");
    expect(within(details).queryByRole("combobox")).toBeNull();
    expect(within(details).getByText(/si l’agent a confirmé le modèle.*si la tâche a démarré/).textContent)
      .toMatch(/identifiant confirmé ne prouve pas le niveau d’effort de raisonnement/);
    await user.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(within(details).getByText("Models by role")).toBeTruthy();
    expect(within(details).getByText("Review").nextElementSibling?.textContent).toContain("Codex · read-only");
    expect(within(details).getByText(/last recorded catalogs/)).toBeTruthy();
    expect(within(details).getByText(/whether the agent confirmed the model.*whether the task started/).textContent)
      .toMatch(/confirmed model ID does not verify reasoning effort/);
    expect(fetch).not.toHaveBeenCalled();
    expect(writes).toEqual([]);
    await user.click(screen.getByRole("radio", { name: /Stop/ }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText("Saved.");
    expect(writes).toEqual([{ on_rejection: "stop" }]);
  });

  it("treats a missing match as unknown, not as a disabled role", async () => {
    reviewNode("node", undefined, []);
    render(<App />);
    const summary = await screen.findByText("Modèles par rôle");
    await userEvent.click(summary);
    const details = within(summary.closest("details")!);
    expect(details.getByText(/Aucune correspondance exacte/)).toBeTruthy();
    expect(details.getByText(/une réponse ou un appel d’outil/)).toBeTruthy();
    expect(details.queryByRole("list")).toBeNull();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Langue de l’interface" }), "English");
    expect(details.getByText(/No exact matches/).textContent).toMatch(/confirmed model ID does not verify reasoning effort/);
  });

  it.each([
    { role: "review", provider: "example", model: { name: "not-an-id" } },
    { role: "review", provider: "example", model: "hidden\u202eid" },
    { role: "unsupported", provider: "example", model: "build" },
    null,
  ])("keeps the review form usable without displaying malformed evidence: %j", async (entry) => {
    reviewNode("node", undefined, [entry]);
    render(<App />);
    expect(await screen.findByRole("radio", { name: /Suivre/, checked: true })).toBeTruthy();
    expect(screen.queryByText("Modèles par rôle")).toBeNull();
  });

  it("shows a failed write without claiming the choice was saved", async () => {
    const writes = reviewNode("stop", async () => false, undefined, threshold);
    render(<App />);
    const section = within(await screen.findByRole("region", { name: "Travail délégué" }));
    await userEvent.click(section.getByRole("radio", { name: /Suivre/ }));
    await userEvent.click(section.getByRole("button", { name: "Enregistrer" }));
    expect((await section.findByRole("alert")).textContent).toContain("Impossible");
    expect(section.queryByRole("status")).toBeNull();
    expect(section.getByRole("radio", { name: /Arrêter/, checked: true })).toBeTruthy();
    expect(section.getByText("Choix enregistré").nextElementSibling?.textContent).toBe("Arrêter au premier rejet");
    expect(writes).toEqual([{ on_rejection: "node" }]);
  });

  it("does not mistake a failed settings reload for a bad stored preference or show a stale value", async () => {
    reviewNode("node", async () => {
      vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
      return true;
    }, [{ role: "review", provider: "codex", model: "outdated" }], threshold);
    render(<App />);
    await userEvent.click(await screen.findByText("Modèles par rôle"));
    expect(screen.getByText("outdated")).toBeTruthy();
    await userEvent.click(await screen.findByRole("radio", { name: /Arrêter/ }));
    await userEvent.click(screen.getByRole("button", { name: "Enregistrer" }));
    expect(await screen.findByText("Impossible de charger les réglages.")).toBeTruthy();
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryByText("Choix enregistré.")).toBeNull();
    expect(screen.queryByText("outdated")).toBeNull();
    expect(screen.queryByText(/2 rejets au même palier/)).toBeNull();
  });

  it.each([undefined, null, "unsupported"])("never edits a missing or unreadable review choice: %s", async (value) => {
    const writes = reviewNode(value, undefined, [{ role: "review", provider: "codex", model: "hidden" }], threshold);
    render(<App />);
    expect(await screen.findByText("Aucune tâche planifiée.")).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
    expect(screen.queryByText("Modèles par rôle")).toBeNull();
    expect(screen.queryByText(/2 rejets au même palier/)).toBeNull();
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

  it("follows another tab's saved language in place, without changing node settings or reconnecting", async () => {
    const fetch = node();
    render(<App />);
    const socket = FakeSocket.last();
    await act(async () => {
      socket.open();
      socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: true });
    });
    const picker = screen.getByRole<HTMLSelectElement>("combobox", { name: "Langue de l’interface" });
    picker.focus();
    const reads = fetch.mock.calls.length;
    // Both writes already happened: an older notification must not undo the current one.
    localStorage.setItem(languageKey, "fr");
    localStorage.setItem(languageKey, "en");
    storageChange(languageKey, "fr");
    expect(picker.value).toBe("en");
    expect(document.documentElement.lang).toBe("en");
    expect(screen.getByRole("heading", { name: "My profile" })).toBeTruthy();
    expect(document.activeElement).toBe(picker);
    expect(localStorage.getItem(languageKey)).toBe("en");
    expect(fetch).toHaveBeenCalledTimes(reads);
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it.each(["removeItem", "clear"] as const)("returns to Automatic after another tab calls %s", async (action) => {
    node();
    localStorage.setItem(languageKey, "en");
    render(<App />);
    const picker = screen.getByRole<HTMLSelectElement>("combobox", { name: "Interface language" });
    if (action === "clear") localStorage.clear();
    else localStorage.removeItem(languageKey);
    // Neither session storage nor unrelated keys are a language change.
    storageChange(languageKey, null, sessionStorage);
    storageChange("unrelated", null);
    expect(picker.value).toBe("en");
    storageChange(action === "clear" ? null : languageKey, null);
    expect(picker.value).toBe("auto");
    expect(document.documentElement.lang).toBe("fr");
    expect(localStorage.getItem(languageKey)).toBeNull();
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-GB"]);
    fireEvent(window, new Event("languagechange"));
    expect(document.documentElement.lang).toBe("en");
    expect(picker.value).toBe("auto");
    expect(await screen.findByText("No scheduled tasks.")).toBeTruthy();
  });

  it("keeps a temporary choice until the tab can save a new one", async () => {
    node();
    render(<App />);
    const picker = screen.getByRole<HTMLSelectElement>("combobox", { name: "Langue de l’interface" });
    vi.spyOn(Storage.prototype, "setItem").mockImplementationOnce(() => { throw new DOMException("Storage full"); });
    await userEvent.selectOptions(picker, "en");
    expect(screen.getByText(/until you reload/)).toBeTruthy();
    localStorage.setItem(languageKey, "fr");
    storageChange(languageKey, "fr");
    expect(picker.value).toBe("en");
    expect(localStorage.getItem(languageKey)).toBe("fr");
    await userEvent.selectOptions(picker, "auto");
    expect(screen.queryByText(/until you reload|rechargement/)).toBeNull();
    localStorage.setItem(languageKey, "en");
    storageChange(languageKey, "en");
    expect(picker.value).toBe("en");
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
