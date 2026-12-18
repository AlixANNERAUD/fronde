import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "./App";
import { hello } from "./test-messages";
import { FakeSocket } from "./test-socket";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it.each([
  ["fr", "Sur quoi travaille-t-on ?", "Modèle"],
  ["en", "What should we work on?", "Model"],
] as const)("keeps the active draft and sends exactly once from the centered entry (%s)", async (
  locale, heading, modelLabel,
) => {
  vi.spyOn(navigator, "languages", "get").mockReturnValue([locale]);
  FakeSocket.install();
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({ peers: [], links: [], can_open: false })));
  history.pushState(null, "", "/new");
  const person = userEvent.setup();
  render(<App />);
  expect(screen.queryByRole("heading", { name: heading })).toBeNull();
  await act(async () => {
    FakeSocket.last().open();
    FakeSocket.last().receive(hello(1, "main", 0));
    FakeSocket.last().receive({
      type: "threads", threads: [], providers: [{
        id: "agent", name: "Local", models: [{ id: "small", name: "Small" }, { id: "large", name: "Large" }],
      }],
    });
  });
  const hero = await screen.findByRole("heading", { name: heading });
  const editor = screen.getByRole("textbox", { name: "Message" });
  await person.type(editor, "Weekend plan");
  await person.selectOptions(screen.getByRole("combobox", { name: modelLabel }), "large");
  expect(screen.getByRole("heading", { name: heading })).toBe(hero);
  expect(screen.getByRole("textbox", { name: "Message" })).toBe(editor);
  editor.focus();
  await person.keyboard("{Enter>4/}");
  expect(FakeSocket.last().sent.filter((message) => message.type === "create")).toEqual([
    expect.objectContaining({ type: "create", provider: "agent", model: "large", text: "Weekend plan" }),
  ]);
  expect(screen.queryByRole("heading", { name: heading })).toBeNull();
});
