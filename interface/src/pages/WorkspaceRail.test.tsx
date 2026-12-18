import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { hello, summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

afterEach(() => {
  localStorage.clear();
  vi.unstubAllGlobals();
});

function viewport(width: number) {
  vi.stubGlobal("innerWidth", width);
  fireEvent(window, new Event("resize"));
}

function workspace(width = 1440) {
  viewport(width);
  FakeSocket.install();
  history.pushState(null, "", "/");
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive(hello(1, "main", 0));
    socket.receive({ type: "threads", threads: [summary(1, "Studio"), summary(2, "Palette")] });
  });
  return socket;
}

const railWidth = () => screen.getByRole("separator", { name: "Largeur des conversations" });
const toggle = () => screen.getByRole("button", { name: "Basculer les conversations" });

it("leaves the center room when narrowing a resized conversation rail", async () => {
  const socket = workspace();
  const grip = railWidth();
  expect(grip.getAttribute("aria-valuenow")).toBe("256");
  expect(grip.getAttribute("aria-valuemin")).toBe("208");
  expect(grip.getAttribute("aria-valuemax")).toBe("800");
  grip.focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(grip.getAttribute("aria-valuenow")).toBe("288");
  viewport(768);
  expect(grip.getAttribute("aria-valuenow")).toBe("208");
  expect(document.activeElement).toBe(grip);
  viewport(1440);
  expect(grip.getAttribute("aria-valuenow")).toBe("288");
  fireEvent.doubleClick(grip);
  expect(grip.getAttribute("aria-valuenow")).toBe("256");
  expect(localStorage.getItem("fronde.rail.width")).toBeNull();
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("collapses and restores the desktop list without replacing its query or the message", async () => {
  const socket = workspace();
  const person = userEvent.setup();
  const search = screen.getByRole<HTMLInputElement>("searchbox");
  const editor = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
  await person.type(editor, "Brouillon");
  await person.type(search, "Pal");
  const control = toggle();
  control.focus();
  await person.keyboard("{Enter}");
  expect(toggle()).toBe(control);
  expect(document.activeElement).toBe(control);
  expect(control.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("searchbox")).toBeNull();
  expect(screen.getByDisplayValue("Brouillon")).toBe(editor);
  await person.keyboard("{Enter}");
  expect(control.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("searchbox")).toBe(search);
  expect(search.value).toBe("Pal");
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("offers search then create in the fixed thread controls without another create link", async () => {
  workspace();
  const rail = within(screen.getByRole("complementary"));
  const home = rail.getByRole("link", { name: "Conversations" });
  home.focus();
  await userEvent.tab();
  expect(document.activeElement).toBe(rail.getByRole("searchbox"));
  await userEvent.tab();
  expect(document.activeElement).toBe(rail.getByRole("link", { name: "Nouvelle conversation" }));
  expect(document.querySelectorAll('a[href="/new"]')).toHaveLength(1);
});
