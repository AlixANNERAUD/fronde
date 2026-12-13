import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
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
