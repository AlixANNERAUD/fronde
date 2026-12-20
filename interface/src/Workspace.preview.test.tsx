import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg, ThreadSummary, TurnOutcome } from "./protocol/generated";
import { navigate } from "./router";
import { AT, assistant, ended, entry, hello, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

const parent = summary(2, "Projet");
const child = summary(3, "Tests", "10:00", { parent: 2, status: "running" });
const other = summary(4, "Revue", "11:00", { parent: 2, unread: true, open_requests: 1 });
const list = (...threads: ThreadSummary[]): ServerMsg => ({ type: "threads", threads });
const report = (seq: number, outcome: TurnOutcome) => entry(seq, {
  type: "child_ended", thread: 3, title: child.title, outcome, summary: "",
});
const actions = (name = "Actions : Projet") => within(screen.getByRole("heading", { name: "Projet" }).closest("header")!)
  .getByRole("button", { name });
const draft = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
const tab = (name = "Aperçu #3") => screen.getByRole("tab", { name });
const open = () => screen.getByRole("link", { name: "Ouvrir la conversation" });

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise(resolve => setTimeout(resolve, 25));
  });
}

async function startReplay(lastSeq: number, ...messages: ServerMsg[]) {
  history.pushState(null, "", "/t/2");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive(hello(2, "main", lastSeq), list(parent, child, other), ...messages);
}

function start(...messages: ServerMsg[]) {
  return startReplay(0, ...messages);
}

async function overview(name?: string) {
  await userEvent.click(actions(name));
  await userEvent.click(screen.getByRole("button", { name: /^(Aperçu de la conversation|Conversation overview)$/ }));
}

async function show(name = "Tests") {
  await overview();
  await userEvent.click(screen.getByRole("button", { name: "Afficher dans le panneau : " + name }));
}

describe("the developer's child preview tab", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", vi.fn(async (address: string) => {
      if (address === "/ws/files/2/raw?path=report.md") {
        return new Response("# Document", { headers: { "content-type": "text/plain" } });
      }
      return Response.json({ entries: [{ name: "report.md", kind: "file", size: 10 }], truncated: false });
    }));
  });
  afterEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it.each(["Files", "Changes"])("moves keyboard focus to Changes from the overview over %s", async previous => {
    localStorage.setItem("fronde.ui.language", "en");
    await start();
    const opener = screen.getByRole("button", { name: "Files" });
    await userEvent.click(opener);
    if (previous === "Changes") await userEvent.click(tab("Changes"));
    const requests = vi.mocked(fetch);
    requests.mockClear();
    await overview("Actions: Projet");
    screen.getByRole("button", { name: "Changes" }).focus();
    await userEvent.keyboard("{Enter}");
    expect(tab("Changes").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("Changes"));
    expect(requests.mock.calls.map(([url]) => url)).toEqual(previous === "Changes" ? [] : ["/ws/files/2/changes?log_id=main"]);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(opener);
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 2, last_seq: 0 }]);
  });

  it("only opens on demand and shows the latest reported turn separately from the current status", async () => {
    await start(report(1, "done"), report(2, "limit"));
    await userEvent.type(draft(), "brouillon");
    expect(screen.queryByRole("dialog")).toBeNull();
    await overview();
    const button = screen.getByRole("button", { name: "Afficher dans le panneau : Tests" });
    button.focus();
    await userEvent.keyboard("{Enter}");
    expect(document.activeElement).toBe(tab());
    const pane = within(screen.getByRole("tabpanel"));
    expect(pane.getByText("En cours")).toBeTruthy();
    expect(pane.getByText("Dernier tour signalé")).toBeTruthy();
    expect(pane.getByText("Limite atteinte")).toBeTruthy();
    expect(pane.getByRole("time").getAttribute("datetime")).toBe(AT);
    expect(pane.queryByText("Terminé")).toBeNull();
    expect(pane.getAllByRole("link")).toEqual([open()]);
    expect(pane.queryByRole("img")).toBeNull();
    expect(open().getAttribute("href")).toBe("/t/3");
    expect(draft().value).toBe("brouillon");
    expect(location.pathname).toBe("/t/2");
    expect(document.title).toBe("(1) Fronde");
    expect(JSON.stringify(localStorage)).not.toContain("Limite atteinte");
    await userEvent.keyboard("{Delete}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(actions());
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.all).toHaveLength(1);
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 2, last_seq: 0 }]);
  });

  it("keeps a restored child through replay, then closes it on a live archive", async () => {
    // The server lists current threads before replaying the parent log.
    await startReplay(7, user(1, "Tests"), assistant(2, "OK"), ended(3),
      report(4, "archived"), report(5, "done"), entry(6, { type: "woken", child_ended: 5 }), ended(7));
    await show();
    expect(document.activeElement).toBe(tab());
    const pane = within(screen.getByRole("tabpanel"));
    expect(pane.getByText("En cours")).toBeTruthy();
    expect(pane.getByText("Terminé")).toBeTruthy();
    expect(pane.getByRole("time").getAttribute("datetime")).toBe(AT);
    await receive(report(8, "archived"));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(actions());
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.all).toHaveLength(1);
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 2, last_seq: 0 }]);
  });

  it.each([
    ["fr", "inside"], ["en", "inside"], ["fr", "draft"], ["en", "draft"], ["fr", "removed"],
  ])("keeps the preview keyboard-accessible during model receipt catch-up (%s, %s)", async (language, finish) => {
    localStorage.setItem("fronde.ui.language", language);
    const english = language === "en";
    const preview = english ? "Preview" : "Aperçu";
    await startReplay(3, report(1, "done"), entry(2, { type: "woken", child_ended: 1 }), ended(3));
    await receive({
      type: "threads", threads: [{ ...parent, model: "small", can_choose_model: true }, child],
      providers: [{ id: "claude", name: "Claude", models: [{ id: "small", name: "Small" }, { id: "large", name: "Large" }] }],
    });
    const menu = english ? "Actions: Projet" : "Actions : Projet";
    await overview(menu);
    await userEvent.click(screen.getByRole("button", { name: english ? "Show in panel: Tests" : "Afficher dans le panneau : Tests" }));
    const selected = tab(preview + " #3");
    const content = screen.getByRole("tabpanel", { name: preview + " #3" });
    const panel = within(content);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: english ? "Model" : "Modèle" }), "large");
    await userEvent.type(draft(), "Suite{Enter}");
    const sent = FakeSocket.last().sent.at(-1);
    if (sent?.type !== "send_on_model" || sent.model !== "large") throw new Error("no model send");
    panel.getByRole("link").focus();
    await receive({ type: "sent_on_model", client_id: sent.client_id, thread: 2, log_id: "main", seq: 4 });
    expect(tab(preview)).toBe(selected);
    expect(selected.hasAttribute("title")).toBe(false);
    expect(panel.getByRole("status").textContent).toMatch(english ? /sync/ : /synchronisation/);
    expect(panel.queryByRole("time")).toBeNull();
    expect(panel.queryByRole("heading")).toBeNull();
    expect(panel.queryByRole("link")).toBeNull();
    expect(document.activeElement).toBe(content);
    await userEvent.tab();
    expect(document.activeElement).toBe(panel.getByRole("button", { name: english ? "Close preview" : "Fermer l’aperçu" }));
    if (finish === "draft") await userEvent.type(draft(), "Notes");
    if (finish === "removed") {
      await receive(list(parent), list(parent, child));
      expect(screen.queryByRole("dialog")).toBeNull();
    }
    await receive(user(4, "Suite"), ended(5));
    if (finish === "removed") expect(screen.queryByRole("dialog")).toBeNull();
    else {
      expect(tab(preview + " #3")).toBe(selected);
      expect(panel.getByText(english ? "Completed" : "Terminé")).toBeTruthy();
      expect(panel.getByRole("link").getAttribute("href")).toBe("/t/3");
      if (finish === "draft") {
        expect(document.activeElement).toBe(draft());
        expect(draft().value).toBe("Notes");
      } else {
        expect(document.activeElement).toBe(content);
        await userEvent.keyboard("{Escape}");
        expect(screen.queryByRole("dialog")).toBeNull();
        expect(document.activeElement).toBe(actions(menu));
      }
    }
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.all).toHaveLength(1);
    expect(FakeSocket.last().sent.map(message => message.type)).toEqual(["hello", "send_on_model"]);
  });

  it("replaces only the preview, preserves a pinned file and leaves the tray and unread mark alone", async () => {
    await start(report(1, "limit"));
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await screen.findByRole("button", { name: "Ouvrir dans un onglet" }));
    await screen.findByRole("heading", { name: "Document" });
    vi.mocked(fetch).mockClear();
    await show();
    expect(document.activeElement).toBe(tab());
    await show("Revue");
    expect(document.activeElement).toBe(tab("Aperçu #4"));
    expect(screen.queryByRole("tab", { name: "Aperçu #3" })).toBeNull();
    expect(screen.queryByText("Dernier tour signalé")).toBeNull();
    const pane = within(screen.getByRole("tabpanel"));
    expect(pane.getByText("Attend ta réponse")).toBeTruthy();
    expect(pane.queryByRole("time")).toBeNull();
    expect(document.title).toBe("(1) Fronde");
    await userEvent.click(tab("report.md"));
    await userEvent.keyboard("{ArrowRight}{Delete}");
    expect(document.activeElement).toBe(tab("report.md"));
    expect(screen.queryByRole("tab", { name: "Aperçu #4" })).toBeNull();
    await show();
    await userEvent.click(screen.getByRole("button", { name: "Fermer l’aperçu" }));
    expect(document.activeElement).toBe(tab("report.md"));
    expect(screen.getByRole("heading", { name: "Document" })).toBeTruthy();
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toHaveLength(1);
  });

  it("returns from a replacement to the actual file, then follows the tab that reselected the preview", async () => {
    await start();
    vi.mocked(fetch).mockImplementationOnce(async () => Response.json({
      entries: ["report.md", "notes.md"].map(name => ({ name, kind: "file", size: 10 })), truncated: false,
    }));
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    for (const path of ["report.md", "notes.md"]) {
      const buttons = await screen.findAllByRole("button", { name: "Ouvrir dans un onglet" });
      await userEvent.click(buttons.find(button => button.getAttribute("aria-description") === path)!);
      await userEvent.click(tab("Fichiers"));
    }
    await userEvent.click(tab("report.md"));
    await screen.findByRole("heading", { name: "Document" });
    vi.mocked(fetch).mockClear();
    await show();
    await show("Revue");
    await userEvent.keyboard("{Delete}");
    expect(document.activeElement).toBe(tab("report.md"));
    expect(screen.getByRole("tabpanel", { name: "report.md" })).toBeTruthy();
    expect(fetch).not.toHaveBeenCalled();

    await show();
    await userEvent.keyboard("{Home}{Enter}{ArrowLeft}{Enter}");
    expect(document.activeElement).toBe(tab("Pull requests"));
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}{Enter}");
    expect(document.activeElement).toBe(tab());
    await userEvent.click(screen.getByRole("button", { name: "Fermer l’aperçu" }));
    expect(document.activeElement).toBe(tab("Pull requests"));
    expect(screen.getByRole("tabpanel", { name: "Pull requests" })).toBeTruthy();
  });

  it("closes just the preview when opened over Pull requests without a pinned file", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.keyboard("{End}{Enter}");
    await show();
    await userEvent.keyboard("{Delete}");
    expect(screen.queryByRole("dialog")).not.toBeNull();
    expect(document.activeElement).toBe(tab("Pull requests"));
    expect(screen.queryByRole("tab", { name: "Aperçu #3" })).toBeNull();
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fichiers" }));
  });

  it.each(["active preview", "inactive file"])("closes only the %s when Delete is held across a focus change", async target => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await screen.findByRole("button", { name: "Ouvrir dans un onglet" }));
    await screen.findByRole("heading", { name: "Document" });
    await show();
    vi.mocked(fetch).mockClear();
    const active = target === "active preview";
    const closed = active ? tab() : tab("report.md");
    const kept = active ? tab("report.md") : tab();
    if (!active) await userEvent.keyboard("{ArrowLeft}");
    await userEvent.keyboard("{Shift>}{Delete}{/Shift}");
    expect(document.activeElement).toBe(closed);
    fireEvent.keyDown(closed, { key: "Delete" });
    expect(closed.isConnected).toBe(false);
    expect(document.activeElement).toBe(kept);
    fireEvent.keyDown(kept, { key: "Delete", repeat: true });
    fireEvent.keyUp(kept, { key: "Delete" });
    expect(document.activeElement).toBe(kept);
    expect(kept.getAttribute("aria-selected")).toBe("true");
    expect(fetch).not.toHaveBeenCalled();
    await userEvent.keyboard("{Delete}");
    expect(kept.isConnected).toBe(false);
    if (active) {
      await userEvent.keyboard("{Delete}");
      expect(document.activeElement).toBe(tab("Fichiers"));
    } else {
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fichiers" }));
    }
  });

  it("does not restore an inactive file closed from the preview", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await screen.findByRole("button", { name: "Ouvrir dans un onglet" }));
    await screen.findByRole("heading", { name: "Document" });
    await show();
    vi.mocked(fetch).mockClear();
    await userEvent.keyboard("{ArrowLeft}{Delete}");
    expect(document.activeElement).toBe(tab());
    await userEvent.keyboard("{Delete}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("does not start a hidden file request when a child disappears over a suspended file", async () => {
    await start();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    const pin = await screen.findByRole("button", { name: "Ouvrir dans un onglet" });
    vi.mocked(fetch).mockImplementationOnce(() => new Promise(() => {}));
    await userEvent.click(pin);
    expect(document.activeElement).toBe(tab("report.md"));
    await show();
    vi.mocked(fetch).mockClear();
    await receive(list(parent, other));
    expect(fetch).not.toHaveBeenCalled();
    expect(tab("report.md")).toBeTruthy();
    expect(screen.queryByRole("tab", { name: "Aperçu #3" })).toBeNull();
    expect(screen.getByText("Cet aperçu n’est plus disponible.")).toBeTruthy();
    expect(document.activeElement).toBe(tab("Aperçu"));
    expect(within(screen.getByRole("tabpanel")).queryByRole("link")).toBeNull();
    await userEvent.click(tab("report.md"));
    expect(screen.queryByRole("tab", { name: "Aperçu" })).toBeNull();
    expect(await screen.findByRole("heading", { name: "Document" })).toBeTruthy();
  });

  it("restores keyboard focus when a focused inactive preview is removed", async () => {
    await start();
    await show();
    await userEvent.click(tab("Fichiers"));
    await userEvent.keyboard("{ArrowRight}");
    expect(document.activeElement).toBe(tab());
    await receive(list(parent, other));
    expect(document.activeElement).toBe(tab("Fichiers"));
  });

  it("updates the selected child's status and reported outcome while leaving the draft focused, then navigates only on request", async () => {
    await start();
    await userEvent.type(draft(), "still here");
    await show();
    draft().focus();
    await receive(report(1, "done"), list(parent, { ...child, title: "Test suite", status: "done" }));
    expect(within(screen.getByRole("tabpanel")).getByText("Terminée")).toBeTruthy();
    expect(within(screen.getByRole("tabpanel")).getByText("Terminé")).toBeTruthy();
    expect(document.activeElement).toBe(draft());
    await userEvent.click(open());
    expect(location.pathname).toBe("/t/3");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(FakeSocket.last().sent.at(-1)).toMatchObject({ type: "hello", thread: 3 });
    await receive(hello(3, "child", 0), list(parent, child));
    act(() => navigate({ view: "thread", id: 2 }));
    await receive(hello(2, "main", 1), list(parent, child));
    expect(draft().value).toBe("still here");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("guards the button and normal, modified and middle clicks across a list change before redraw", async () => {
    await start(report(1, "done"));
    await overview();
    const button = screen.getByRole("button", { name: "Afficher dans le panneau : Tests" });
    const removed = list(parent, { ...child, parent: 8 });
    act(() => {
      FakeSocket.last().receive(removed);
      fireEvent.click(button);
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    await receive(list(parent, child));
    await userEvent.keyboard("{Escape}{Escape}");
    await waitFor(() => expect(actions().getAttribute("aria-expanded")).toBe("false"));
    await show();
    const link = open();
    act(() => {
      FakeSocket.last().receive(removed);
      FakeSocket.last().receive(list(parent, child));
      expect(fireEvent.click(link, { metaKey: true })).toBe(false);
      expect(fireEvent(link, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }))).toBe(false);
      fireEvent.click(link);
    });
    expect(location.pathname).toBe("/t/2");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(actions());
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toHaveLength(1);
  });

  it("does not restart Changes if the child disappears just before closing its preview", async () => {
    await start();
    const files = screen.getByRole("button", { name: "Fichiers" });
    await userEvent.click(files);
    await userEvent.click(tab("Modifications"));
    await show();
    vi.mocked(fetch).mockClear();
    const close = screen.getByRole("button", { name: "Fermer l’aperçu" });
    act(() => {
      FakeSocket.last().receive(list(parent, other));
      fireEvent.click(close);
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(files);
    expect(fetch).not.toHaveBeenCalled();
  });

  it("does not restore a folder through a stale close button while the socket is closing", async () => {
    await start();
    vi.mocked(fetch).mockImplementationOnce(() => new Promise(() => {}));
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await show();
    vi.mocked(fetch).mockClear();
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    fireEvent.click(screen.getByRole("button", { name: "Fermer l’aperçu" }));
    expect(fetch).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("cancels a stale link on socket close and never carries a reported turn into a new owner", async () => {
    await start(report(1, "error"));
    await show();
    const socket = FakeSocket.last();
    socket.readyState = FakeSocket.CLOSED;
    fireEvent.click(open());
    expect(location.pathname).toBe("/t/2");
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    await act(async () => {
      socket.drop(1006);
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    await act(async () => FakeSocket.last().open());
    await receive({ type: "hello", thread: 2, user: "another", log_id: "main", last_seq: 1 }, list(parent, child));
    expect(screen.queryByRole("dialog")).toBeNull();
    await show();
    expect(screen.queryByText("Dernier tour signalé")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("localizes the preview and removes it when its child is archived, without loading Files", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await start({
      type: "entry", seq: 1, at: AT,
      event: { type: "child_ended", thread: 3, title: "Tests", outcome: "refused", summary: "", truncated: true },
    });
    await overview("Actions: Projet");
    await userEvent.click(screen.getByRole("button", { name: "Show in panel: Tests" }));
    expect(document.activeElement).toBe(tab("Preview #3"));
    expect(screen.getByText("Last reported turn")).toBeTruthy();
    expect(screen.getByText("Refused")).toBeTruthy();
    expect(screen.queryByText("Response shortened")).toBeNull();
    expect(screen.getByRole("link", { name: "Open conversation" })).toBeTruthy();
    await receive(list(parent, { ...child, archived: true }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });
});
