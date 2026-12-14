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
