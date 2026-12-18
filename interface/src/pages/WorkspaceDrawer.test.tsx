import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

afterEach(() => {
  localStorage.clear();
  vi.unstubAllGlobals();
});

function open(path = "/", narrow = true) {
  FakeSocket.install();
  const media = Object.assign(new EventTarget(), { matches: narrow });
  vi.stubGlobal("matchMedia", (query: string) => query === "(width < 48rem)" ? media : new EventTarget());
  history.pushState(null, "", path);
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive(hello(1, "main", 0));
    socket.receive({ type: "threads", threads: [summary(1, "Studio"), summary(2, "Palette")] });
  });
  const resize = (matches: boolean) => act(() => {
    media.matches = matches;
    media.dispatchEvent(new Event("change"));
  });
  return { socket, resize };
}

const drawer = () => screen.getByRole("dialog", { name: "Conversations" });
const trigger = () => screen.getByRole("button", { name: "Conversations" });

it("opens and closes the mobile conversation drawer without leaving the draft or making a history entry", async () => {
  const { socket } = open();
  const person = userEvent.setup();
  const message = screen.getByRole("textbox", { name: "Message" });
  await person.type(message, "Brouillon");
  expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull();
  const count = history.length;
  const toggle = trigger();
  await person.click(toggle);
  const panel = drawer();
  expect(panel.getAttribute("aria-modal")).toBe("true");
  expect(location.pathname).toBe("/");
  expect(history.length).toBe(count);
  expect(within(panel).getByRole("link", { name: "Nouvelle conversation" }).getAttribute("href")).toBe("/new");
  expect(document.querySelectorAll('a[href="/new"]')).toHaveLength(1);
  expect(message.closest("[inert]")).toBeTruthy();
  await person.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Conversations" })).toBeNull();
  expect(document.activeElement).toBe(toggle);
  expect(screen.getByDisplayValue("Brouillon")).toBe(message);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("keeps the query and focused field when a mobile drawer becomes a desktop rail", async () => {
  const { socket, resize } = open();
  const person = userEvent.setup();
  await person.click(trigger());
  const field = within(drawer()).getByRole("searchbox");
  await person.type(field, "Pal");
  resize(false);
  expect(screen.queryByRole("dialog", { name: "Conversations" })).toBeNull();
  expect(within(screen.getByRole("complementary")).getByRole("searchbox")).toBe(field);
  expect(screen.getByDisplayValue("Pal")).toBe(field);
  expect(document.activeElement).toBe(field);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("closes after selecting even the current thread but preserves the full list address", async () => {
  open();
  const person = userEvent.setup();
  await person.click(trigger());
  await person.click(within(drawer()).getByRole("link", { name: /^Studio/ }));
  expect(location.pathname).toBe("/");
  expect(screen.queryByRole("dialog", { name: "Conversations" })).toBeNull();
  await person.click(trigger());
  await person.click(within(drawer()).getByRole("link", { name: "Conversations" }));
  expect(location.pathname).toBe("/threads");
  expect(screen.queryByRole("dialog", { name: "Conversations" })).toBeNull();
  expect(screen.getByRole("heading", { name: "Conversations" })).toBeTruthy();
});
