// The thread list: the sub-agents of a thread fold behind a button, and each row shows its state.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ThreadSummary } from "../protocol/generated";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

describe("the thread list", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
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

  const search = () => screen.getByRole("searchbox", { name: "Rechercher par titre" }) as HTMLInputElement;

  it("translates an open search without replacing its query, focused result or links", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await show(
      "/threads",
      summary(1, "Fronde"),
      summary(2, "Budget été", "12:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(3, "Devis été", "11:00", { parent: 1 }),
      summary(4, "Archive été", "10:00", { archived: true }),
      summary(5, "Automne", "09:00", { settled: true }),
    );
    const field = search();
    const sent = FakeSocket.last().sent.length;
    await userEvent.type(field, "ete{ArrowDown}");
    const first = row("Budget été");
    expect(document.activeElement).toBe(first);
    expect(screen.getByText("3 résultats")).toBeTruthy();

    languages.mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("searchbox", { name: "Search by title", description: /Enter.*Escape/ })).toBe(field);
    expect(field.placeholder).toBe("Search by title");
    expect(field.value).toBe("ete");
    expect(document.activeElement).toBe(first);
    expect(screen.getByText("3 results").getAttribute("aria-live")).toBe("polite");
    const results = screen.getByRole("list", { name: "Search results" });
    expect(within(results).getAllByRole("link").map((link) => link.getAttribute("href"))).toEqual([
      "/t/2", "/t/3", "/t/4",
    ]);
    expect(first.textContent).toContain("Snoozed");
    expect(row("Devis été").textContent).toContain("Active · sub-agent");
    expect(row("Archive été").textContent).toContain("Archived");
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(field);
    await userEvent.clear(field);
    await userEvent.type(field, "automne");
    expect(screen.getByText("1 result")).toBeTruthy();
    expect(row("Automne").textContent).toContain("Resolved");
    await userEvent.type(field, "x");
    expect(screen.getByText("No results")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect(document.activeElement).toBe(field);
    expect(field.value).toBe("");
    expect(FakeSocket.last().sent).toHaveLength(sent);
  });

  it("uses the chosen language for list actions, groups and accessible row states", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await show(
      "/threads",
      summary(1, "Fronde", "12:00", { pinned: true }),
      summary(2, "Projet", "11:00", { status: "running" }),
      summary(3, "Audit", "10:00", { parent: 2, status: "queued" }),
      summary(4, "Devis", "09:00", { status: "failed" }),
      summary(5, "Choix", "08:00", { open_requests: 1 }),
      summary(6, "Pause", "07:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(7, "Clos", "06:00", { settled: true }),
      summary(8, "Archivé", "05:00", { archived: true }),
      summary(9, "Suite", "04:00", { unread: true }),
    );
    expect(screen.getByRole("link", { name: "New conversation" }).getAttribute("href")).toBe("/new");
    expect(screen.getByText("Snoozed (1)")).toBeTruthy();
    expect(screen.getByText("Resolved (1)")).toBeTruthy();
    expect(screen.getByText("Archived (1)")).toBeTruthy();
    expect(row("Pause").textContent).toContain("until ");
    expect(screen.getByRole("link", { name: /^Pinned.*Fronde/ })).toBeTruthy();
    expect(row("Projet").textContent).toContain("Running");
    expect(row("Devis").textContent).toContain("Failed");
    expect(row("Choix").textContent).toContain("Waiting for your reply");
    expect(screen.getByRole("link", { name: /^Suite.*Unread/ })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Hide sub-agents" }));
    expect(within(row("Projet")).getByText("1 sub-agent")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Show sub-agents" }));
    expect(screen.getByRole("link", { name: /^Audit.*Queued.*sub-agent/ })).toBeTruthy();
  });

  it("keeps the list usable if a snooze date cannot be formatted", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await show("/threads", summary(1, "Fronde"), summary(2, "Pause", "11:00", { snoozed_until: "invalid" }));
    expect(row("Pause").getAttribute("href")).toBe("/t/2");
    expect(row("Pause").textContent).not.toContain("until");
  });

  it("clears the search with Escape while the clear button is focused", async () => {
    await show("/threads", summary(1, "Fronde"));
    const keyboard = userEvent.setup();
    await keyboard.type(search(), "fro");
    await keyboard.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Effacer la recherche" }));
    await keyboard.keyboard("{Escape}");
    expect(search().value).toBe("");
    expect(document.activeElement).toBe(search());
  });

  it("returns focus to search when a node update removes the focused result", async () => {
    const home = summary(1, "Fronde");
    const other = summary(2, "Garage", "11:00");
    const parked = summary(3, "Garage 2", "09:00");
    await show("/", home, other, parked);
    await userEvent.type(search(), "garage{ArrowDown}");
    expect(document.activeElement?.getAttribute("href")).toBe("/t/2");
    await receive(home, other, { ...parked, title: "Garage occupé" });
    expect(document.activeElement?.getAttribute("href")).toBe("/t/2");
    await receive(home, { ...other, title: "Atelier" }, parked);
    expect(document.activeElement).toBe(search());
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(row("Garage 2"));
    const draft = screen.getByRole("textbox", { name: "Message" });
    await userEvent.click(draft);
    await receive(home, other, { ...parked, title: "Au parking" });
    expect(document.activeElement).toBe(draft);
  });

  it.each([
    { language: "fr", searchName: "Rechercher par titre", change: "resolved" },
    { language: "en", searchName: "Search by title", change: "removed" },
  ])("returns focus to the sidebar search when the focused row is $change ($language)", async ({ language, searchName, change }) => {
    localStorage.setItem("fronde.ui.language", language);
    const home = summary(1, "Studio", "12:00");
    const leaving = summary(2, "Travaux", "11:00");
    const other = summary(3, "Garage", "10:00");
    await show("/", home, leaving, other);
    const user = userEvent.setup();
    const sidebar = within(screen.getByRole("complementary"));
    const field = sidebar.getByRole<HTMLInputElement>("searchbox", { name: searchName });
    const first = row("Studio");
    const previous = FakeSocket.last().sent.length;
    first.focus();
    await user.keyboard("{ArrowDown}");
    const focused = row("Travaux");
    expect(document.activeElement).toBe(focused);

    const changed = { ...leaving, title: "Travaux demain" };
    await receive(home, changed, other);
    expect(document.activeElement).toBe(focused);
    await receive(home, other, ...(change === "resolved" ? [{ ...changed, settled: true }] : []));
    expect(focused.isConnected).toBe(false);
    expect(document.activeElement).toBe(field);
    expect(field.value).toBe("");
    await user.tab();
    expect(document.activeElement?.getAttribute("href")).toBe("/new");

    const draft = screen.getByRole("textbox", { name: "Message" });
    await user.type(draft, "Notes");
    await receive(home);
    expect(document.activeElement).toBe(draft);
    expect(draft).toHaveProperty("value", "Notes");
    expect(location.pathname).toBe("/");
    expect(FakeSocket.last().sent).toHaveLength(previous);
  });

  it("starts each edited query at the top without moving the unfiltered list", async () => {
    const home = summary(1, "Fronde");
    const garage = summary(2, "Garage", "11:00");
    await show("/threads", home, garage, summary(3, "Garage 2", "09:00"));
    const list = row("Fronde").closest("ul")!.parentElement!;
    list.scrollTop = 60;
    await userEvent.type(search(), "gara");
    const results = screen.getByRole("list", { name: "Résultats de la recherche" });
    results.scrollTop = 80;
    await userEvent.keyboard("ge");
    expect(results.scrollTop).toBe(0);
    await userEvent.keyboard("{Escape}");
    expect(list.scrollTop).toBe(60);
  });

  it("searches on the list page, moves between matches and clears without changing folds or sending input", async () => {
    await show(
      "/threads",
      summary(1, "Fronde", "09:00"),
      summary(2, "Budget été", "12:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(3, "Autre", "11:00"),
      summary(4, "Devis été", "10:00", { parent: 3 }),
    );
    const field = search();
    const group = screen.getByText("En pause (1)").closest("details")!;
    await userEvent.click(screen.getByText("En pause (1)"));
    expect(group.open).toBe(true);
    const sent = FakeSocket.last().sent.length;
    await userEvent.type(field, "ete");
    const results = screen.getByRole("list", { name: "Résultats de la recherche" });
    expect(within(results).getAllByRole("link").map((link) => link.getAttribute("href"))).toEqual(["/t/2", "/t/4"]);
    expect(row("Budget été").textContent).toContain("En pause");
    expect(row("Devis été").textContent).toContain("sous-agent");
    expect(screen.queryByRole("link", { name: /^Autre/ })).toBeNull();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(row("Budget été"));
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(row("Devis été"));
    await userEvent.keyboard("{ArrowUp}{ArrowUp}");
    expect(document.activeElement).toBe(field);
    await userEvent.keyboard("{ArrowDown}{Escape}");
    expect(document.activeElement).toBe(field);
    expect(field.value).toBe("");
    expect(screen.queryByRole("link", { name: /^Devis été/ })).toBeNull();
    expect(screen.getByText("En pause (1)").closest("details")?.open).toBe(true);
    expect(FakeSocket.last().sent).toHaveLength(sent);
    expect(location.href).not.toContain("ete");
    expect(JSON.stringify(localStorage)).not.toContain("ete");
  });

  it("opens an archived result with Enter, never while composing or using a modifier", async () => {
    await show("/threads", summary(1, "Fronde"), summary(2, "Préparation", "11:00", { archived: true }));
    await userEvent.type(search(), "prepa");
    fireEvent.keyDown(search(), { key: "Enter", isComposing: true });
    fireEvent.keyDown(search(), { key: "Enter", ctrlKey: true });
    expect(location.pathname).toBe("/threads");
    await userEvent.keyboard("{Enter}");
    expect(location.pathname).toBe("/t/2");
    expect(FakeSocket.last().sent.at(-1)).toEqual({ type: "hello", thread: 2, last_seq: 0 });
    expect(screen.getByRole("heading", { name: "Préparation" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
  });

  it("updates matches in the sidebar without losing the draft, and returns focus after clearing", async () => {
    const home = summary(1, "Fronde");
    await show("/", home, summary(2, "Autre"));
    const draft = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(draft, "garage");
    const field = search();
    await userEvent.type(field, "garage{Enter}");
    expect(screen.getByText("Aucun résultat")).toBeTruthy();
    expect(location.pathname).toBe("/");
    await receive(home, summary(2, "Garage"));
    expect(screen.getByText("1 résultat")).toBeTruthy();
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(location.pathname).toBe("/t/2");
    expect(row("Garage").getAttribute("aria-current")).toBe("page");
    await userEvent.click(screen.getByRole("button", { name: "Effacer la recherche" }));
    expect(field.value).toBe("");
    expect(document.activeElement).toBe(field);
    await userEvent.click(row("Fronde"));
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("garage");
  });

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
    await act(async () => FakeSocket.last().receive(hello(2, "garage", 0)));
    // Something more while it is open is seen too.
    await receive(done(1, "Fronde", "09:00"), done(2, "Garage", "11:00"));
    expect(screen.queryByText("Nouveau")).toBeNull();
    await userEvent.click(row("Fronde"));
    expect(screen.queryByText("Nouveau")).toBeNull();
  });

  it.each(["visible", "hidden"] as const)("tracks only the open mobile conversation in a %s tab", async visibility => {
    vi.stubGlobal("matchMedia", (query: string) => Object.assign(new EventTarget(), {
      matches: query === "(width < 48rem)",
    }));
    vi.spyOn(document, "visibilityState", "get").mockReturnValue(visibility);
    await show("/", done(1, "Studio", "09:00"), done(2, "Garage", "08:00"));
    await receive(done(1, "Studio", "10:00"), done(2, "Garage", "11:00"));
    expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Conversations" }));
    expect(screen.getByRole("dialog", { name: "Conversations" })).toBeTruthy();
    expect(location.pathname).toBe("/");
    expect(row("Studio").textContent?.includes("Nouveau")).toBe(visibility === "hidden");
    expect(row("Garage").textContent).toContain("Nouveau");
    expect(FakeSocket.last().sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it.each(["desktop", "phone"])("does not mark an earlier session's list seen on %s", async layout => {
    vi.stubGlobal("matchMedia", (query: string) => Object.assign(new EventTarget(), {
      matches: layout === "phone" && query === "(width < 48rem)",
    }));
    const visible = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await show("/", done(1, "Studio", "09:00"), done(2, "Garage", "08:00"));
    await receive(done(1, "Studio", "10:00"), done(2, "Garage", "11:00"));
    // The visibility callback can run before React draws the replacement hello.
    act(() => {
      FakeSocket.last().receive({ type: "hello", thread: 1, user: "other", log_id: "other", last_seq: 0 });
      visible.mockReturnValue("visible");
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await userEvent.click(screen.getByRole(layout === "phone" ? "button" : "link", { name: "Conversations" }));
    expect(row("Studio").textContent).toContain("Nouveau");
    expect(row("Garage").textContent).toContain("Nouveau");
    expect(FakeSocket.last().sent.every(({ type }) => type === "hello")).toBe(true);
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

  it("moves through visible conversation links across open groups without opening any thread", async () => {
    await show("/", summary(1, "Studio"), summary(2, "Devis", "10:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(3, "Garage", "10:00", { settled: true }), summary(4, "Jardin", "10:00", { archived: true }));
    const user = userEvent.setup();
    const draft = screen.getByRole("textbox", { name: "Message" });
    await user.type(draft, "À conserver");
    const sent = FakeSocket.last().sent.length;
    await user.click(screen.getByText("Réglés (1)"));
    await user.click(screen.getByText("Archivées (1)"));
    row("Studio").focus();
    const move = async (keys: string, title: string) => {
      await user.keyboard(keys);
      expect(document.activeElement).toBe(row(title));
    };
    await move("{ArrowDown}", "Garage"); // Skip the closed snoozed group.
    await move("{ArrowDown}", "Jardin");
    await move("{ArrowDown}", "Jardin"); // Do not wrap at either end.
    await move("{ArrowUp}", "Garage");
    await move("{ArrowUp}", "Studio");
    await move("{ArrowUp}", "Studio");

    await user.click(screen.getByText("En pause (1)"));
    row("Garage").focus();
    await move("{ArrowUp}", "Devis");
    await move("{ArrowUp}", "Studio");
    expect(draft).toHaveProperty("value", "À conserver");
    expect(location.pathname).toBe("/");
    expect(FakeSocket.last().sent).toHaveLength(sent);
  });

  it("leaves modified navigation keys to the browser on a conversation link", async () => {
    await show("/", summary(1, "Studio", "12:00"), summary(2, "Garage", "10:00"));
    const first = row("Studio");
    first.focus();
    for (const modifier of ["altKey", "ctrlKey", "metaKey", "shiftKey", "isComposing"]) {
      expect(fireEvent.keyDown(first, { key: "ArrowDown", [modifier]: true })).toBe(true);
      expect(document.activeElement).toBe(first);
    }
  });

  it("dismisses actions on Tab to the next row without opening a thread or stealing focus", async () => {
    await show("/threads", summary(1, "Fronde", "12:00"), summary(2, "Garage", "11:00", { unread: true }));
    const user = userEvent.setup();
    const sent = FakeSocket.last().sent.length;
    const first = screen.getByRole("button", { name: "Actions : Fronde" });
    first.focus();
    await user.keyboard("{Enter}");
    const menu = screen.getByRole("group", { name: "Actions : Fronde" });
    for (const action of within(menu).getAllByRole("button")) {
      await user.tab();
      expect(document.activeElement).toBe(action);
    }
    await user.tab();
    expect(document.activeElement).toBe(row("Garage"));
    expect(first.getAttribute("aria-expanded")).toBe("false");
    expect(menu.isConnected).toBe(false);

    await user.keyboard("{Escape}{Tab}{Enter}");
    const second = screen.getByRole("button", { name: "Actions : Garage" });
    expect(document.activeElement).toBe(second);
    expect(second.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getAllByRole("group", { name: /^Actions :/ })).toHaveLength(1);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(row("Garage"));
    expect(second.getAttribute("aria-expanded")).toBe("false");
    expect(location.pathname).toBe("/threads");
    expect(FakeSocket.last().sent).toHaveLength(sent);
  });

  it("dismisses the last menu when focus returns to the start of the page", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await show("/threads", summary(1, "Fronde", "12:00"), summary(2, "Garage", "11:00"));
    const user = userEvent.setup();
    const trigger = screen.getByRole("button", { name: "Actions: Garage" });
    await user.click(trigger);
    const menu = screen.getByRole("group", { name: "Actions: Garage" });
    within(menu).getAllByRole("button").at(-1)!.focus();
    await user.tab();
    await user.tab();
    expect(document.activeElement).toBe(screen.getAllByRole("link")[0]);
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
  });

  it("translates an open snooze menu without losing focus, a custom date or its confirmation", async () => {
    vi.useFakeTimers({ now: new Date(2026, 11, 11, 10), toFake: ["Date"] });
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await show("/threads", summary(1, "Fronde"), summary(2, "Été"));
    const user = userEvent.setup();
    const sent = FakeSocket.last().sent;
    const before = sent.length;
    const trigger = screen.getByRole("button", { name: "Actions : Été" });
    await user.click(trigger);
    await user.click(screen.getByRole("button", { name: "Mettre en pause" }));
    const date = screen.getByLabelText<HTMLInputElement>("Autre date");
    fireEvent.change(date, { target: { value: "2026-12-12T11:30" } });
    const tomorrow = screen.getByRole("button", { name: "Demain (09:00)" });
    tomorrow.focus();

    languages.mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("button", { name: "Actions: Été", expanded: true })).toBe(trigger);
    const menu = within(screen.getByRole("group", { name: "Actions: Été" }));
    const times = within(menu.getByRole("group", { name: "Snooze until" }));
    expect(times.getByRole("button", { name: "Tomorrow (09:00)" })).toBe(tomorrow);
    expect(document.activeElement).toBe(tomorrow);
    expect(times.getByLabelText("Custom date")).toBe(date);
    expect(date.value).toBe("2026-12-12T11:30");
    expect(sent).toHaveLength(before);
    await user.click(times.getByRole("button", { name: "Snooze until this date" }));
    expect(sent.slice(before)).toEqual([{
      type: "organize", thread: 2, change: { type: "snooze", until: new Date(2026, 11, 12, 11, 30).toISOString() },
    }]);
  });

  it("keeps the English header actions, date validation and title controls local until a choice", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await show("/t/1", summary(1, "Fronde"));
    const header = within(screen.getByRole("banner"));
    const trigger = header.getByRole("button", { name: "Actions: Fronde" });
    const user = userEvent.setup();
    const sent = FakeSocket.last().sent.length;
    await user.click(trigger);
    const menu = within(header.getByRole("group", { name: "Actions: Fronde" }));
    expect(menu.queryByRole("button", { name: "Archive" })).toBeNull();
    await user.click(menu.getByRole("button", { name: "Snooze" }));
    await user.click(menu.getByRole("button", { name: "Snooze until this date" }));
    expect(menu.getByRole("alert").textContent).toBe("Choose a date and time.");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    await user.click(trigger);
    await user.click(header.getByRole("button", { name: "Rename" }));
    expect(document.activeElement).toBe(header.getByRole("textbox", { name: "New title" }));
    expect(header.getByRole("button", { name: "Save title" })).toBeTruthy();
    await user.click(header.getByRole("button", { name: "Cancel" }));
    expect(FakeSocket.last().sent).toHaveLength(sent);
  });

  it("offers only applicable English actions and sends the original changes", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await show("/threads", summary(1, "Fronde"), summary(2, "Été", "10:00", { pinned: true }),
      summary(3, "Clos", "09:00", { archived: true }));
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Actions: Été" }));
    const menu = within(screen.getByRole("group", { name: "Actions: Été" }));
    expect(menu.getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Rename", "Unpin", "Snooze", "Resolve", "Mark unread", "Archive",
    ]);
    await user.click(menu.getByRole("button", { name: "Mark unread" }));
    expect(FakeSocket.last().sent.at(-1)).toEqual({ type: "organize", thread: 2, change: { type: "mark_unread" } });
    await user.click(screen.getByText("Archived (1)"));
    await user.click(screen.getByRole("button", { name: "Actions: Clos" }));
    const archived = within(screen.getByRole("group", { name: "Actions: Clos" }));
    expect(archived.getAllByRole("button").map((b) => b.textContent)).toEqual(["Rename", "Unarchive"]);
    await user.click(archived.getByRole("button", { name: "Unarchive" }));
    expect(FakeSocket.last().sent.at(-1)).toEqual({ type: "archive", thread: 3, archived: false });
  });

  it("keeps the snooze choices open on internal focus moves and returns to the trigger on Escape", async () => {
    await show("/threads", summary(1, "Fronde"));
    const user = userEvent.setup();
    const sent = FakeSocket.last().sent.length;
    const trigger = screen.getByRole("button", { name: "Actions : Fronde" });
    await user.click(trigger);
    await user.click(screen.getByRole("button", { name: "Mettre en pause" }));
    const date = screen.getByLabelText("Autre date");
    await user.click(date);
    await user.click(screen.getByRole("group", { name: "Mettre en pause jusqu’à" }));
    expect(date.isConnected).toBe(true);
    await user.click(date);
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Mettre en pause à cette date" }));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    expect(FakeSocket.last().sent).toHaveLength(sent);
  });

  it("reserves a full mobile touch target for nested folds without opening the thread", async () => {
    const title = "Examen " + "x".repeat(120);
    await show(
      "/threads",
      summary(1, "Fronde"),
      summary(2, "Projet", "11:00", { parent: 1 }),
      summary(3, title, "10:00", { parent: 2 }),
      summary(4, "Détail", "09:00", { parent: 3, status: "running" }),
    );
    const link = row(title);
    const fold = within(link.closest("li")!).getByRole("button", { name: "Masquer les sous-agents", expanded: true });
    // jsdom has no layout: check the responsive column and that the button fills it.
    expect([...fold.parentElement!.classList]).toEqual(expect.arrayContaining(["w-11", "shrink-0", "md:w-6"]));
    expect([...fold.classList]).toEqual(expect.arrayContaining(["w-full", "h-11", "md:h-11"]));

    fold.focus();
    await userEvent.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Afficher les sous-agents", expanded: false })).toBe(fold);
    expect(screen.queryByRole("link", { name: /^Détail/ })).toBeNull();
    expect(document.activeElement).toBe(fold);
    await userEvent.keyboard(" ");
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    expect(row("Détail")).toBeTruthy();
    expect(location.pathname).toBe("/threads");

    await userEvent.click(link);
    expect(location.pathname).toBe("/t/3");
  });

  it.each([
    { language: "fr", depth: 3, path: "/threads" },
    { language: "fr", depth: 3, path: "/t/1" },
    { language: "en", depth: 3, path: "/threads" },
    { language: "en", depth: 3, path: "/t/1" },
    { language: "fr", depth: 4, path: "/threads" },
    { language: "en", depth: 4, path: "/threads" },
  ])("lets long $language snooze details and status wrap at depth $depth on $path", async ({ language, depth, path }) => {
    vi.useFakeTimers({ now: new Date(2026, 8, 24, 16), toFake: ["Date"] });
    localStorage.setItem("fronde.ui.language", language);
    const fr = language === "fr";
    const until = new Date(2028, 10, 29, 23, 59);
    const snoozed_until = until.toISOString();
    const title = "Examen " + "x".repeat(100);
    // Depth three is the node limit; exercise one extra level of indentation as a stress case.
    const parents = Array.from({ length: depth }, (_, i) =>
      summary(i + 2, `Parent ${i}`, "10:00", { snoozed_until, parent: i ? i + 1 : undefined }),
    );
    const updated = depth === 3 ? new Date(2026, 8, 24, 14, 37) : new Date(2025, 8, 27, 9);
    await show(
      path,
      summary(1, "Fronde"),
      ...parents,
      summary(depth + 2, title, "10:00", {
        parent: depth + 1, snoozed_until, updated_at: updated.toISOString(), open_requests: 1,
      }),
    );
    await userEvent.click(screen.getByText(`${fr ? "En pause" : "Snoozed"} (${depth + 1})`));
    const list = screen.getByRole("navigation", { name: "Conversations" });
    const link = within(list).getByRole("link", { name: new RegExp(`^${title}`) });
    const wake = within(link).getByText(fr ? /^jusqu’au / : /^until /);
    const when = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(until);
    expect(wake.textContent).toBe(fr ? "jusqu’au 29/11/2028 à 23:59" : `until ${when}`);
    expect(wake.getAttribute("datetime")).toBe(snoozed_until);
    const details = wake.parentElement!;
    // Chrome joins adjacent inline labels if the hidden dots also own both spaces.
    const spoken = details.cloneNode(true) as HTMLElement;
    spoken.querySelectorAll('[aria-hidden="true"]').forEach((dot) => dot.remove());
    expect(spoken.textContent).toBe(
      [depth === 3 ? "14:37" : "27/09/2025", wake.textContent, fr ? "sous-agent" : "sub-agent"].join(" "),
    );
    const status = within(link).getByText(fr ? "Attend ta réponse" : "Waiting for your reply");
    // The desktop sidebar can be narrower than the phone page. Neither depends on a viewport breakpoint.
    expect([...details.classList]).toEqual(expect.arrayContaining(["min-w-0", "wrap-anywhere"]));
    expect([...status.classList]).toEqual(expect.arrayContaining(["max-w-full", "wrap-anywhere"]));
    expect(details.closest(".truncate")).toBeNull();
    expect(link.getAttribute("href")).toBe(`/t/${depth + 2}`);
  });

  it("bounds the row actions to the list without constraining the title menu", async () => {
    await show("/t/1", summary(1, "Fronde"), summary(2, "Garage"));
    const user = userEvent.setup();
    const sent = FakeSocket.last().sent.length;
    const list = within(screen.getByRole("navigation", { name: "Conversations" }));
    const heading = within(screen.getByRole("banner"));
    const name = "Actions : Fronde";
    const trigger = list.getByRole("button", { name });
    await user.click(trigger);
    const menu = list.getByRole("group", { name });
    await user.click(within(menu).getByRole("button", { name: "Mettre en pause" }));
    const date = within(menu).getByLabelText("Autre date");
    // In jsdom, verify the sizing context and cap. The trigger alone is only one icon wide.
    expect([...menu.closest("ul")!.classList]).toContain("@container/threads");
    expect([...date.parentElement!.classList]).toContain("@max-[16rem]/threads:flex-wrap");
    expect([...menu.classList]).toContain("max-w-[100cqi]");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    await user.click(heading.getByRole("button", { name }));
    expect([...heading.getByRole("group", { name }).classList]).not.toContain("max-w-[100cqi]");
    expect(FakeSocket.last().sent).toHaveLength(sent);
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
