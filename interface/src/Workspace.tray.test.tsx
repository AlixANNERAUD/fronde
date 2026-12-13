import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg, ThreadSummary } from "./protocol/generated";
import { entry, hello, summary } from "./test-messages";
import { FakeSocket } from "./test-socket";

const home = summary(1, "Fronde");
const run = summary(2, "Monthly check", "11:00", { open_requests: 1 });
const child = summary(3, "Review", "10:00", { parent: 2, open_requests: 2 });
const list = (...threads: ThreadSummary[]): ServerMsg => ({ type: "threads", threads });
const card = (seq: number, id: number) => entry(seq, {
  type: "request",
  id,
  card: { kind: "permission", title: "Check changes", options: [{ id: "yes", kind: "allow_once" }] },
});
const closed = (seq: number, id: number) =>
  entry(seq, { type: "request_closed", id, outcome: { type: "declined" } });
const tray = () => within(screen.getByRole("navigation", { name: "Demandes en attente" }));

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

async function start(...messages: ServerMsg[]) {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive(...messages);
}

describe("the pending request tray", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    localStorage.clear();
    vi.unstubAllGlobals();
  });

  it("counts a folded run and its child once each, then focuses only the chosen live card", async () => {
    localStorage.setItem("fronde-thread-folds", JSON.stringify({ 2: true }));
    const listed = list(home, run, child, { ...child, id: 4, archived: true });
    await start(hello(1, "home", 0), listed, listed);
    expect(document.title).toBe("(3) Fronde");
    expect(tray().getAllByRole("link").map((link) => link.getAttribute("href"))).toEqual(["/t/2", "/t/3"]);
    await userEvent.click(tray().getByRole("link", { name: "Review (2)" }));
    expect(location.pathname).toBe("/t/3");
    await receive(hello(3, "child", 2), listed, card(1, 7));
    expect(screen.queryByRole("navigation", { name: "Demandes en attente" })).toBeNull();
    await receive(card(2, 8), card(2, 8));
    expect(document.title).toBe("(3) Fronde");
    expect(tray().getByRole("button", { name: "1. Check changes" }).getAttribute("aria-controls")).toBe("request-7");
    const jump = tray().getByRole("button", { name: "2. Check changes" });
    expect(jump.getAttribute("aria-controls")).toBe("request-8");
    const target = document.getElementById("request-8")!;
    target.scrollIntoView = vi.fn();
    jump.focus();
    await userEvent.keyboard("{Enter}");
    expect(target.scrollIntoView).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(target);
    expect(FakeSocket.last().sent.map((message) => message.type)).toEqual(["hello", "hello"]);
    await receive(closed(3, 8), closed(4, 7));
    expect(document.title).toBe("(1) Fronde");
    expect(tray().getByRole("status").textContent).toBe("1 demande en attente");
    expect(tray().queryByRole("button")).toBeNull();
  });

  it("keeps the focused request control visible as the mobile keyboard opens and closes", async () => {
    let mobile = false;
    let compact = false;
    let resize = () => {};
    const disconnect = vi.fn();
    vi.stubGlobal("matchMedia", (query: string) => ({
      get matches() { return mobile && (!query.includes("height") || compact); },
    }));
    vi.stubGlobal("ResizeObserver", class {
      constructor(callback: () => void) { resize = callback; }
      observe() {}
      disconnect = disconnect;
    });
    const form = entry(2, {
      type: "request",
      id: 8,
      card: {
        kind: "form",
        fields: [
          { type: "text", key: "place", title: "Lieu", required: true },
          {
            type: "choice", key: "time", question: "Quand ?", options: [{ label: "Midi" }],
            multi: false, other: false, required: true,
          },
        ],
      },
    });
    await start(hello(1, "home", 2), list(home), card(1, 7), form);
    const choice = within(document.getElementById("request-7")!).getByRole("button");
    const questions = within(document.getElementById("request-8")!);
    await userEvent.click(questions.getByRole("button", { name: "Ajouter une précision" }));
    for (const control of [
      choice,
      questions.getByRole("radio"),
      questions.getByRole("textbox", { name: "Lieu" }),
      questions.getByRole("textbox", { name: "Précision" }),
    ]) {
      control.scrollIntoView = vi.fn();
      control.focus();
      mobile = false;
      resize();
      expect(control.scrollIntoView).not.toHaveBeenCalled();
      mobile = true;
      compact = true;
      resize();
      expect(control.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
      compact = false;
      resize();
      expect(control.scrollIntoView).toHaveBeenCalledTimes(2);
      expect(document.activeElement).toBe(control);
    }
    const draft = screen.getByRole("textbox", { name: "Message" });
    draft.scrollIntoView = vi.fn();
    draft.focus();
    resize();
    expect(draft.scrollIntoView).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(draft);
    expect(FakeSocket.last().sent.map((message) => message.type)).toEqual(["hello"]);
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    expect(disconnect).toHaveBeenCalledOnce();
  });

  it("rechecks the socket, the card and the destination before a queued redraw", async () => {
    await start(hello(1, "home", 1), list(home, run), card(1, 7));
    const socket = FakeSocket.last();
    const jump = tray().getByRole("button", { name: "Check changes" });
    const link = tray().getByRole("link", { name: "Monthly check (1)" });
    const target = document.getElementById("request-7")!;
    target.scrollIntoView = vi.fn();
    socket.readyState = FakeSocket.CLOSED;
    fireEvent.click(jump);
    expect(target.scrollIntoView).not.toHaveBeenCalled();
    expect(fireEvent.click(link, { ctrlKey: true })).toBe(false);
    socket.readyState = FakeSocket.OPEN;
    socket.receive(closed(2, 7));
    socket.receive(list(home, { ...run, archived: true }));
    fireEvent.click(jump);
    fireEvent.click(link);
    expect(target.scrollIntoView).not.toHaveBeenCalled();
    expect(location.pathname).toBe("/");
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("keeps the inbox local to the node even in simple mode, and clears it on disconnect", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await start({ type: "hello", thread: 1, log_id: "home", last_seq: 0, simple: true, no_sign_in: true },
      list(home, run));
    const inbox = within(screen.getByRole("navigation", { name: "Pending requests" }));
    expect(inbox.getByRole("status").textContent).toBe("1 pending request");
    expect(inbox.getByRole("link").getAttribute("href")).toBe("/t/2");
    await act(async () => FakeSocket.last().drop(1006));
    expect(document.title).toBe("Fronde");
    expect(screen.queryByRole("navigation", { name: "Pending requests" })).toBeNull();
  });
});
