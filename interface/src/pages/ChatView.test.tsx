import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { navigate } from "../router";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  ["fr", "Fichiers", "Modèle"],
  ["en", "Files", "Model"],
])("keeps the conversation and the draft model in place around the files panel (%s)", async (language, files, model) => {
  FakeSocket.install();
  vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
  vi.stubGlobal("fetch", async () => Response.json({ root: "/demo", entries: [], truncated: false }));
  const person = userEvent.setup();
  const title = "A conversation with a long title that should remain accessible";
  history.pushState(null, "", "/");
  render(<App />);
  const socket = FakeSocket.last();
  const list = (can_choose_model: boolean) => socket.receive({
    type: "threads",
    threads: [summary(1, title, "12:00", { model: "one", can_choose_model })],
    providers: [{ id: "claude", name: "Atelier", models: [{ id: "one", name: "Nova" }, { id: "two", name: "Vega" }] }],
  });
  act(() => {
    socket.open();
    socket.receive(hello(1, "main", 0));
    list(false);
  });

  const header = within(screen.getByRole("banner"));
  expect(await header.findByRole("heading", { name: title })).toBeTruthy();
  expect(header.getByText("Atelier · Nova")).toBeTruthy();
  expect(screen.queryByRole("combobox", { name: model })).toBeNull();
  act(() => list(true));
  const picker = await screen.findByRole("combobox", { name: model }) as HTMLSelectElement;
  expect(header.queryByText("Atelier · Nova")).toBeNull();
  const editor = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
  await person.type(editor, "Draft");
  await person.selectOptions(picker, "two");
  const opener = header.getByRole("button", { name: files });
  opener.focus();
  await person.keyboard("{Enter}");
  expect(document.activeElement).toBe(screen.getByRole("tab", { name: files, selected: true }));
  expect(opener.getAttribute("aria-pressed")).toBe("true");
  await person.keyboard("{Escape}");
  expect(document.activeElement).toBe(opener);
  expect(opener.getAttribute("aria-pressed")).toBe("false");
  expect(screen.getByRole("textbox", { name: "Message" })).toBe(editor);
  expect(editor.value).toBe("Draft");
  expect(screen.getByRole("combobox", { name: model })).toBe(picker);
  expect(picker.value).toBe("two");
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

async function openWorkspace() {
  FakeSocket.install();
  const compact = Object.assign(new EventTarget(), { matches: false });
  vi.stubGlobal("matchMedia", (query: string) => query === "(width < 48rem)" ? compact : new EventTarget());
  history.pushState(null, "", "/");
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive(hello(1, "main", 0));
    socket.receive({ type: "threads", threads: [summary(1, "Studio")] });
    socket.receive({
      type: "usage", reserve: 30, usage: [],
      accounts: [{ account: "test", provider: "codex", running: 0, idle: 0, queued: 0 }],
    });
  });
  const sidebar = await screen.findByRole("complementary");
  const header = screen.getByRole("banner");
  const editor = screen.getByRole("textbox", { name: "Message" });
  const files = within(header).getByRole("button", { name: "Fichiers" });
  const resize = (matches: boolean) => act(() => {
    compact.matches = matches;
    compact.dispatchEvent(new Event("change"));
  });
  return { sidebar, header, editor, files, socket, resize };
}

it("moves workspace actions into the drawer without replacing the editor or thread tools", async () => {
  const { sidebar, header, editor, files, socket, resize } = await openWorkspace();
  await userEvent.type(editor, "Brouillon");
  function check(container: HTMLElement) {
    for (const name of ["Conversations", "Nouvelle conversation", "Mes connexions", "Réglages"]) {
      expect(container.contains(within(container).getByRole("link", { name }))).toBe(true);
    }
    for (const name of ["Abonnements", "Se déconnecter"]) {
      expect(container.contains(within(container).getByRole("button", { name }))).toBe(true);
    }
  }
  check(sidebar);
  resize(true);
  expect(screen.queryByRole("complementary")).toBeNull();
  expect(document.activeElement).toBe(editor);
  const open = screen.getByRole("button", { name: "Conversations" });
  await userEvent.click(open);
  check(screen.getByRole("dialog", { name: "Conversations" }));
  await userEvent.click(screen.getByRole("button", { name: "Fermer les conversations" }));
  expect(document.activeElement).toBe(open);
  editor.focus();
  resize(false);
  check(screen.getByRole("complementary"));
  expect(within(header).getByRole("button", { name: "Fichiers" })).toBe(files);
  expect(screen.getByDisplayValue("Brouillon")).toBe(editor);
  expect(document.activeElement).toBe(editor);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it.each(["rail", "phone"])("finishes an interrupted rename in the %s list, never on resize", async (destination) => {
  const { sidebar, socket, resize } = await openWorkspace();
  const person = userEvent.setup();
  await person.click(within(sidebar).getByRole("button", { name: "Actions : Studio" }));
  await person.click(within(sidebar).getByRole("button", { name: "Renommer" }));
  const title = within(sidebar).getByRole("textbox");
  await person.clear(title);
  await person.type(title, "Nouveau titre");
  resize(true);
  expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull();
  const menu = screen.getByRole("button", { name: "Conversations" });
  expect(document.activeElement).toBe(menu);
  expect(document.querySelectorAll('a[href="/new"]')).toHaveLength(0);
  if (destination === "phone") {
    await person.keyboard("{Enter}");
    const drawer = screen.getByRole("dialog", { name: "Conversations" });
    expect(location.pathname).toBe("/");
    expect(within(drawer).getByDisplayValue("Nouveau titre")).toBe(title);
    expect(document.querySelectorAll('a[href="/new"]')).toHaveLength(1);
    await person.click(title);
  } else {
    resize(false);
  }
  expect(screen.getByDisplayValue("Nouveau titre")).toBe(title);
  expect(document.activeElement).toBe(title);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  await person.keyboard(" final{Enter}");
  expect(socket.sent.at(-1)).toEqual({ type: "rename", thread: 1, title: "Nouveau titre final" });
});

it("retains a rail search without stealing focus back from the mobile editor", async () => {
  const { editor, socket, resize } = await openWorkspace();
  const search = screen.getByRole("searchbox");
  await userEvent.type(search, "Stud");
  resize(true);
  expect(screen.queryByRole("searchbox")).toBeNull();
  await userEvent.type(editor, "Suite");
  resize(false);
  expect(screen.getByDisplayValue("Stud")).toBe(search);
  expect(screen.getByRole("list", { name: "Résultats de la recherche" }).textContent).toContain("Studio");
  expect(screen.getByDisplayValue("Suite")).toBe(editor);
  expect(document.activeElement).toBe(editor);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it.each([
  ["link", "Réglages"], ["link", "Mes connexions"], ["button", "Se déconnecter"], ["button", "Abonnements"],
  ["link", "Conversations"], ["link", "Nouvelle conversation"],
])("parks focus on the drawer opener and then restores the visible %s %s", async (role, name) => {
  const { socket, resize } = await openWorkspace();
  screen.getByRole(role, { name }).focus();
  resize(true);
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Conversations" }));
  resize(false);
  const container = screen.getByRole("complementary");
  expect(document.activeElement).toBe(within(container).getByRole(role, { name }));
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("uses Conversations when a new chat has no compact create action", async () => {
  const { resize, socket } = await openWorkspace();
  act(() => navigate({ view: "new", fromMachine: true }));
  const create = screen.getByRole("link", { name: "Nouvelle conversation" });
  create.focus();
  resize(true);
  expect(screen.queryByRole("link", { name: "Nouvelle conversation" })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Conversations" }));
  resize(false);
  expect(document.activeElement).toBe(create);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it.each(["hidden", "aria-hidden", "inert", "aria-disabled"])("skips a rail target that became %s", async (attribute) => {
  const { resize } = await openWorkspace();
  const search = screen.getByRole("searchbox");
  search.focus();
  resize(true);
  search.setAttribute(attribute, "true");
  resize(false);
  expect(document.activeElement).toBe(screen.getByRole("link", { name: "Conversations" }));
});

it("keeps the subscription details and keyboard target open across layout changes", async () => {
  const { socket, resize } = await openWorkspace();
  const meter = screen.getByRole("button", { name: "Abonnements" });
  await userEvent.click(meter);
  const account = screen.getByRole("button", { name: /Codex · test/ });
  await userEvent.click(account);
  resize(true);
  expect(screen.queryByRole("button", { name: /Codex · test/ })).toBeNull();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Conversations" }));
  await userEvent.keyboard("{Enter}");
  const drawer = screen.getByRole("dialog", { name: "Conversations" });
  expect(within(drawer).getByRole("button", { name: /Codex · test/, expanded: true })).toBe(account);
  expect(document.activeElement).toBe(account);
  resize(false);
  expect(within(screen.getByRole("complementary")).getByRole("button", { name: /Codex · test/, expanded: true })).toBe(account);
  expect(document.activeElement).toBe(account);
  expect(document.querySelectorAll("#usage-meter, #usage-panel")).toHaveLength(2);
  await userEvent.keyboard("{Escape}");
  expect(document.activeElement).toBe(meter);
  expect(screen.queryByRole("group", { name: "Utilisation des abonnements" })).toBeNull();
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

async function editTitle(language = "en") {
  FakeSocket.install();
  vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
  history.pushState(null, "", "/");
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive(hello(1, "main", 0));
    socket.receive({ type: "threads", threads: [summary(1, "Home"), summary(2, "Other")] });
  });
  const banner = await screen.findByRole("banner");
  const header = within(banner);
  const actions = () => header.getByRole("button", { name: /^Actions/ });
  const draft = await screen.findByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
  await userEvent.type(draft, "Draft");
  await userEvent.click(actions());
  await userEvent.click(header.getByRole("button", { name: /^(Renommer|Rename)$/ }));
  const title = header.getByRole("textbox");
  expect(document.activeElement).toBe(title);
  return { actions, banner, draft, header, socket, title };
}

it.each([["fr", "Escape"], ["en", "Cancel"]])("returns focus to this header's Actions after cancellation (%s, %s)", async (language, action) => {
  const { actions, draft, header, socket, title } = await editTitle(language);
  await userEvent.clear(title);
  await userEvent.keyboard("{Enter}");
  expect(header.getByRole("alert")).toBeTruthy();
  expect(document.activeElement).toBe(title);
  if (action === "Escape") await userEvent.keyboard("{Escape}");
  else await userEvent.click(header.getByRole("button", { name: "Cancel" }));
  expect(document.activeElement).toBe(actions());
  expect(actions().getAttribute("aria-expanded")).toBe("false");
  expect(draft.value).toBe("Draft");
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it.each(["Home", "Updated"])("keeps a composing title open and does not restore Actions after saving %s", async (text) => {
  const { actions, socket, title } = await editTitle();
  fireEvent.keyDown(title, { key: "Escape", isComposing: true });
  expect(document.activeElement).toBe(title);
  await userEvent.clear(title);
  await userEvent.keyboard(`${text}{Enter}`);
  expect(document.activeElement).not.toBe(actions());
  expect(socket.sent.slice(1)).toEqual(text === "Home" ? [] : [{ type: "rename", thread: 1, title: text }]);
});

it.each(["hidden", "aria-disabled", "inert", "aria-hidden", "elsewhere"])("skips a hidden, disabled or superseded trigger (%s)", async (reason) => {
  const { actions, banner, draft, title } = await editTitle();
  if (reason === "elsewhere") draft.focus();
  else banner.setAttribute(reason, "true");
  fireEvent.keyDown(title, { key: "Escape" });
  if (reason !== "elsewhere") banner.removeAttribute(reason);
  expect(document.activeElement).not.toBe(actions());
  if (reason === "elsewhere") expect(document.activeElement).toBe(draft);
});

it("does not focus the next conversation's Actions when navigating during cancellation", async () => {
  const { title } = await editTitle();
  act(() => {
    fireEvent.keyDown(title, { key: "Escape" });
    navigate({ view: "thread", id: 2 });
  });
  const header = within(screen.getByRole("banner"));
  const next = await header.findByRole("button", { name: "Actions: Other" });
  expect(document.activeElement).not.toBe(next);
});

it("uses a resting mobile prompt without replacing the editor, draft, or send target", async () => {
  FakeSocket.install();
  vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
  vi.stubGlobal("matchMedia", (query: string) => Object.assign(new EventTarget(), {
    matches: query === "(width < 640px)" || query === "(width < 48rem)",
  }));
  history.pushState(null, "", "/");
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: false });
    socket.receive({ type: "threads", threads: [summary(1, "Studio")] });
  });
  const person = userEvent.setup();
  const expand = () => screen.getByRole("button", { name: "Expand composer" });
  const editor = document.querySelector<HTMLTextAreaElement>("#message");
  expect(editor).toBeTruthy();
  expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
  expand().focus();
  fireEvent.keyDown(expand(), { key: "Enter", shiftKey: true });
  fireEvent.click(expand());
  expect(screen.getByRole("textbox", { name: "Message" })).toBe(editor);
  expect(document.activeElement).toBe(editor);
  expect(fireEvent.keyDown(editor!, { key: "Enter", shiftKey: true, repeat: true })).toBe(false);
  fireEvent.keyUp(editor!, { key: "Enter" });
  await person.type(editor!, "Same draft");
  await person.click(screen.getByRole("heading", { name: "Studio" }));
  expect(expand().textContent).toBe("Same draft");
  expect(editor!.value).toBe("Same draft");
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  await person.click(expand());
  expect(document.activeElement).toBe(editor);
  await person.keyboard("{Shift>}{Enter}{/Shift}Second line");
  await person.click(screen.getByRole("heading", { name: "Studio" }));
  expect(screen.queryByRole("button", { name: "Expand composer" })).toBeNull();
  expect(editor!.value).toBe("Same draft\nSecond line");
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});
