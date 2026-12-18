import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { App } from "../App";
import { navigate } from "../router";
import { summary } from "../test-messages";
import { FakeSocket } from "../test-socket";

afterEach(() => {
  localStorage.clear();
  vi.unstubAllGlobals();
});

function open(path = "/", simple = false) {
  FakeSocket.install();
  const fetch = vi.fn(async (url: string) => {
    if (url.startsWith("/ws/files/")) return Response.json({ root: "/studio", entries: [], truncated: false });
    if (url === "/auth/machines") return Response.json({ peers: [], can_open: false, links: [] });
    if (url === "/auth/services") return Response.json([]);
    if (url === "/auth/settings") return Response.json({ accounts: [], restart_needed: false, on_rejection: "node", schedules: [] });
    throw new Error("Unintended request: " + url);
  });
  vi.stubGlobal("fetch", fetch);
  history.pushState(null, "", path);
  render(<App />);
  const socket = FakeSocket.last();
  act(() => {
    socket.open();
    socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple });
    socket.receive({ type: "threads", threads: [summary(1, "Studio")] });
    socket.receive({ type: "usage", reserve: 30, usage: [],
      accounts: [{ account: "test", provider: "codex", running: 0, idle: 0, queued: 0 }] });
  });
  return { socket, fetch };
}

const gear = () => screen.getByRole("link", { name: "Réglages" });
const settings = () => screen.getByRole("dialog", { name: "Réglages" });
const close = () => within(settings()).getByRole("link", { name: "Retour à la conversation" });

it("keeps the original inert workspace through settings navigation and closes to the opener's entry", async () => {
  const { socket, fetch } = open();
  const person = userEvent.setup();
  const editor = screen.getByRole("textbox", { name: "Message" });
  await person.type(editor, "Brouillon");
  const opener = gear();
  await person.click(opener);
  expect(location.pathname).toBe("/settings");
  expect(settings().contains(document.activeElement)).toBe(true);
  expect(editor.isConnected).toBe(true);
  expect(editor.closest("[inert]")).toBeTruthy();
  await person.click(within(settings()).getByRole("link", { name: "Mes connexions" }));
  expect(location.pathname).toBe("/connections");
  const go = vi.spyOn(history, "go").mockImplementation(() => undefined);
  try {
    await person.click(close());
    expect(go).toHaveBeenCalledWith(-2);
  } finally {
    go.mockRestore();
  }
  act(() => navigate({ view: "thread", id: 1 }, true));
  expect(screen.queryByRole("dialog", { name: "Réglages" })).toBeNull();
  expect(screen.getByDisplayValue("Brouillon")).toBe(editor);
  expect(editor.closest("[inert]")).toBeNull();
  expect(document.activeElement).toBe(opener);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  expect(fetch.mock.calls.map(([url]) => url).sort()).toEqual(
    ["/auth/settings", "/auth/settings", "/auth/services", "/auth/machines"].sort(),
  );
});

it("retains the unsent new conversation at /new and does not create it when opening preferences", async () => {
  const { socket } = open("/new?from=machines");
  const person = userEvent.setup();
  const editor = await screen.findByRole("textbox", { name: "Message" });
  await person.type(editor, "Premier brouillon");
  await person.click(gear());
  expect(settings()).toBeTruthy();
  expect(editor.isConnected).toBe(true);
  const go = vi.spyOn(history, "go").mockImplementation(() => undefined);
  try {
    await person.click(close());
    expect(go).toHaveBeenCalledWith(-1);
  } finally {
    go.mockRestore();
  }
  act(() => navigate({ view: "new", fromMachine: true }, true));
  expect(location.pathname+location.search).toBe("/new?from=machines");
  expect(screen.getByDisplayValue("Premier brouillon")).toBe(editor);
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});

it("does not paint or open a conversation behind Settings reached through a direct link", async () => {
  const { socket } = open("/settings");
  expect(settings()).toBeTruthy();
  expect(document.querySelector("#message")).toBeNull();
  const go = vi.spyOn(history, "go");
  try {
    await userEvent.click(close());
    expect(go).not.toHaveBeenCalled();
  } finally {
    go.mockRestore();
  }
  expect(location.pathname).toBe("/");
  expect(await screen.findByRole("textbox", { name: "Message" })).toBeTruthy();
  expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
});
