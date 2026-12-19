import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { Workspace } from "./pages/Workspace";
import { navigate } from "./router";
import type { ServerMsg, ThreadSummary } from "./protocol/generated";
import { Session } from "./session";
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

  it("groups even folded and filtered conversations without creating a portable or clickable target", async () => {
    localStorage.setItem("fronde-thread-folds", JSON.stringify({ 2: true }));
    const listed = list(home, run, { ...child, title: run.title }, { ...child, id: 4, archived: true });
    await start(hello(1, "home", 0), listed, listed);
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    await userEvent.type(screen.getByRole("searchbox"), "missing");
    const toggle = screen.getByRole("button", { name: "3 demandes en attente" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    toggle.focus();
    await userEvent.keyboard("{Enter}");
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    const groups = within(screen.getByRole("list", { name: "Demandes en attente" }));
    expect(groups.getAllByRole("listitem")).toHaveLength(2);
    expect(groups.getAllByText(run.title)).toHaveLength(2);
    expect(groups.getByText("#2").closest("li")?.textContent).toContain("1 demande en attente");
    expect(groups.getByText("#3").closest("li")?.textContent).toContain("2 demandes en attente");
    expect(groups.queryByRole("link")).toBeNull();
    expect(groups.queryByRole("button")).toBeNull();
    await userEvent.click(groups.getByText("#3"));
    expect(location.pathname).toBe("/threads");
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("keeps keyboard focus on the scroll area during reordering and withdraws it on disconnect", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    history.pushState(null, "", "/threads");
    render(<App />);
    const socket = FakeSocket.last();
    await act(async () => socket.open());
    await receive(hello(1, "home", 0), list(home, run, child));
    const toggle = screen.getByRole("button", { name: "3 pending requests" });
    const groups = () => screen.queryByRole("list", { name: "Pending requests" });
    socket.readyState = FakeSocket.CLOSED;
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    socket.readyState = FakeSocket.OPEN;
    await userEvent.click(toggle);
    await userEvent.keyboard("{Escape}");
    expect(groups()).toBeNull();
    await userEvent.click(toggle);
    await userEvent.tab();
    const area = groups();
    expect(document.activeElement).toBe(area);
    await receive(list(home, run, { ...child, pinned: true }));
    expect(area?.firstElementChild?.textContent).toContain(child.title);
    expect(document.activeElement).toBe(area);
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(toggle);
    expect(groups()).toBeNull();
    await userEvent.click(toggle);
    await act(async () => socket.drop(1006));
    expect(document.title).toBe("Fronde");
    expect(screen.queryByRole("button", { name: /pending requests/ })).toBeNull();
    expect(groups()).toBeNull();
  });

  it.each([
    ["fr", "3 demandes en attente", "Demandes en attente", true],
    ["en", "3 pending requests", "Pending requests", false],
  ])("uses one Escape per layer when the mobile inbox has focus (%s)", async (language, count, label, focusList) => {
    localStorage.setItem("fronde.ui.language", language);
    const mobile = Object.assign(new EventTarget(), { matches: true });
    vi.stubGlobal("matchMedia", (query: string) => query === "(width < 48rem)" ? mobile : new EventTarget());
    await start(hello(1, "home", 0), list(home, run, child));
    const opener = screen.getByRole("button", { name: "Conversations" });
    const person = userEvent.setup();
    opener.focus();
    await person.keyboard("{Enter}");
    const drawer = screen.getByRole("dialog", { name: "Conversations" });
    const inbox = within(drawer);
    const toggle = inbox.getByRole("button", { name: count });
    toggle.focus();
    await person.keyboard("{Enter}");
    const pending = inbox.getByRole("list", { name: label });
    if (focusList) await person.tab();
    expect(document.activeElement).toBe(focusList ? pending : toggle);

    await person.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Conversations" })).toBe(drawer);
    expect(inbox.queryByRole("list", { name: label })).toBeNull();
    expect(document.activeElement).toBe(toggle);
    fireEvent.keyDown(toggle, { key: "Escape", repeat: true });
    expect(screen.queryByRole("dialog", { name: "Conversations" })).toBe(drawer);

    await person.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Conversations" })).toBeNull();
    expect(document.activeElement).toBe(opener);
    expect(location.pathname).toBe("/");
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("never opens a cached conversation or sends its cursor after a change of node", async () => {
    history.pushState(null, "", "/t/3");
    render(<App />);
    const first = FakeSocket.last();
    await act(async () => first.open());
    await receive(hello(3, "old-child", 1), list(home, run, child), card(1, 901));
    expect(document.getElementById("request-901")).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    await userEvent.click(document.getElementById("tl-1")!);
    await receive(hello(1, "old-home", 0), list(home, run, child));
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    const toggle = () => screen.queryByRole("button", { name: /^\d+ demandes? en attente$/ });
    await userEvent.click(toggle()!);
    await act(async () => first.drop(1006));
    expect(toggle()).toBeNull();
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    const next = FakeSocket.last();
    expect(next).not.toBe(first);
    await act(async () => next.open());
    const before = [...next.sent];
    first.receive(list(home, run, child));
    await receive(hello(1, "new-home", 0));
    expect(toggle()).toBeNull();
    await receive(list(home, summary(3, "New run", "12:00", { open_requests: 1 })));
    expect(toggle()?.getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(toggle()!);
    const groups = within(document.getElementById(toggle()!.getAttribute("aria-controls")!)!);
    expect(groups.queryByText(child.title)).toBeNull();
    await userEvent.click(groups.getByText("New run"));
    expect(next.sent).toEqual(before);
    expect(document.getElementById("request-901")).toBeNull();
    expect(location.pathname).toBe("/threads");
  });

  it.each([
    { user: undefined }, { user: " " }, { log_id: "" }, { no_sign_in: true },
  ])("withholds the list inbox without an identified signed-in stream: %o", async (missing) => {
    history.pushState(null, "", "/threads");
    render(<App />);
    await act(async () => FakeSocket.last().open());
    await receive({ type: "hello", thread: 1, log_id: "home", last_seq: 0, user: "owner", ...missing }, list(home, run));
    expect(document.title).toBe("Fronde");
    expect(screen.queryByRole("button", { name: /demande en attente/ })).toBeNull();
  });

  it("withdraws the list count when the current conversation is no longer listed", async () => {
    await start(hello(1, "home", 0), list(home, run));
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    const toggle = screen.getByRole("button", { name: "1 demande en attente" });
    FakeSocket.last().receive(list(run));
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    await receive(list(run));
    expect(document.title).toBe("Fronde");
    expect(screen.queryByRole("button", { name: /demande en attente/ })).toBeNull();
  });

  it("withdraws the grouped counts even when sign-in navigation stalls", async () => {
    const signedOut = vi.fn();
    const session = new Session({ thread: 1, url: "wss://node.example.test/ws", onCreated: vi.fn(), onSignedOut: signedOut });
    const stop = session.start();
    try {
      render(<Workspace place={{ view: "list" }} session={session} />);
      await act(async () => FakeSocket.last().open());
      await receive(hello(1, "home", 0), list(home, run));
      expect(document.title).toBe("(1) Fronde");
      await userEvent.click(screen.getByRole("button", { name: "1 demande en attente" }));
      expect(screen.getByRole("list", { name: "Demandes en attente" }).textContent).toContain(run.title);
      await act(async () => FakeSocket.last().drop(4401));
      expect(signedOut).toHaveBeenCalledOnce();
      expect(document.title).toBe("Fronde");
      expect(screen.queryByRole("list", { name: "Demandes en attente" })).toBeNull();
    } finally {
      stop();
    }
  });

  describe.each(["local", "relayed"])("same-thread permission replay in the %s UI", (mode) => {
    const initial = { type: "hello", thread: 2, last_seq: 0 };
    const resume = { type: "hello", thread: 2, log_id: "monthly", last_seq: 1 };
    const frames = () => FakeSocket.all.map((socket) => socket.sent);
    const allow = () => screen.getByRole("button", { name: "Autoriser une fois" });
    const send = () => screen.getByRole("button", { name: "Envoyer" });

    afterEach(() => {
      document.cookie = "fronde_peer_name=; Path=/; Max-Age=0";
    });

    function expectNoPendingCount() {
      expect(screen.queryByRole("navigation", { name: "Demandes en attente" })).toBeNull();
      expect(document.title).toBe("Fronde");
    }

    function expectPaused(status: string) {
      expect(screen.getByText(status).getAttribute("role")).toBe("status");
      expect(screen.queryByText("Tu es sur portable.") !== null).toBe(mode === "relayed");
      expect(allow().hasAttribute("disabled")).toBe(true);
      expect(send().hasAttribute("disabled")).toBe(true);
      expectNoPendingCount();
    }

    async function reconnect(openRequests: 0 | 1) {
      if (mode === "relayed") document.cookie = "fronde_peer_name=portable; Path=/";
      history.pushState(null, "", "/t/2");
      render(<App />);
      const first = FakeSocket.last();
      await act(async () => first.open());
      await receive(hello(2, "monthly", 1), list(home, run), card(1, 7));
      expect(tray().getByRole("status").textContent).toBe("1 demande en attente");
      expect(allow().hasAttribute("disabled")).toBe(false);
      await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Brouillon");
      expect(send().hasAttribute("disabled")).toBe(false);

      await act(async () => first.drop(1006));
      expectPaused("Reconnexion…");
      await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
      const next = FakeSocket.last();
      expect(next).not.toBe(first);
      expect(next.url).toBe(first.url);
      expect(new URL(next.url).host).toBe(location.host);
      await act(async () => next.open());
      expectPaused("Connexion…");
      expect(frames()).toEqual([[initial], [resume]]);

      await receive(
        hello(2, "monthly", 3), list(home, { ...run, open_requests: openRequests }),
        entry(2, { type: "notice", text: "Monthly update" }),
      );
      expectPaused("Synchronisation de la conversation…");
      expect(frames()).toEqual([[initial], [resume]]);
    }

    it("keeps a permission closed during the interruption out of the tray", async () => {
      await reconnect(0);
      await receive(closed(3, 7));
      expect(screen.queryByText("Synchronisation de la conversation…")).toBeNull();
      expect(screen.getByText("Refusée")).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Autoriser une fois" })).toBeNull();
      expectNoPendingCount();
      expect(send().hasAttribute("disabled")).toBe(false);
      expect(screen.getByDisplayValue("Brouillon")).toBeTruthy();
      expect(frames()).toEqual([[initial], [resume]]);
    });

    it("answers a still-open permission only on click and waits for the server to close it", async () => {
      await reconnect(1);
      await receive(entry(3, { type: "notice", text: "Review pending" }));
      expect(screen.queryByText("Synchronisation de la conversation…")).toBeNull();
      expect(allow().hasAttribute("disabled")).toBe(false);
      expect(frames()).toEqual([[initial], [resume]]);
      expect(tray().getByRole("button", { name: "Check changes" }).getAttribute("aria-controls")).toBe("request-7");
      await userEvent.click(allow());
      const answer = { type: "answer", id: 7, response: { type: "permission", choice: "yes" } };
      expect(frames()).toEqual([[initial], [resume, answer]]);
      expect(allow().hasAttribute("disabled")).toBe(true);
      expect(tray().getByRole("status").textContent).toBe("1 demande en attente");
      await receive(entry(4, { type: "request_closed", id: 7, outcome: { type: "answered", summary: "Autorisée" } }));
      expect(screen.getByText("Autorisée")).toBeTruthy();
      expect(screen.queryByRole("button", { name: "Autoriser une fois" })).toBeNull();
      expectNoPendingCount();
      expect(screen.getByDisplayValue("Brouillon")).toBeTruthy();
      expect(frames()).toEqual([[initial], [resume, answer]]);
    });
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
    vi.stubGlobal("matchMedia", (query: string) => new class extends EventTarget {
      get matches() { return mobile && (!query.includes("height") || compact); }
    });
    vi.stubGlobal("ResizeObserver", class {
      private timeline = false;
      constructor(private readonly callback: () => void) {}
      observe(target: Element) {
        if (target.hasAttribute("data-quote-view")) {
          this.timeline = true;
          resize = this.callback;
        }
      }
      disconnect() { if (this.timeline) disconnect(); }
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
    act(() => navigate({ view: "list" }));
    expect(disconnect).toHaveBeenCalledOnce();
  });

  it("retargets a replacement even when the title and pending count stay the same", async () => {
    await start(hello(1, "home", 1), list(home), card(1, 7));
    const socket = FakeSocket.last();
    const jump = () => tray().getByRole("button", { name: "Check changes" });
    const previous = jump();
    expect(tray().getByRole("status").textContent).toBe("1 demande en attente");
    expect(previous.getAttribute("aria-controls")).toBe("request-7");
    const old = document.getElementById("request-7")!;
    old.scrollIntoView = vi.fn();
    socket.receive(closed(2, 7));
    socket.receive(card(3, 8));
    expect(previous.isConnected).toBe(true);
    fireEvent.click(previous);
    expect(document.activeElement).not.toBe(old);
    expect(old.scrollIntoView).not.toHaveBeenCalled();

    await waitFor(() => expect(jump().getAttribute("aria-controls")).toBe("request-8"));
    expect(tray().getByRole("status").textContent).toBe("1 demande en attente");
    const current = document.getElementById("request-8")!;
    current.scrollIntoView = vi.fn();
    await userEvent.click(jump());
    expect(current.scrollIntoView).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(current);
    expect(socket.sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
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
