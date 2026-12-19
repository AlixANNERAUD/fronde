import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg } from "./protocol/generated";
import { hello, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

async function open(path = "/") {
  history.pushState(null, "", path);
  render(<App />);
  await act(async () => FakeSocket.last().open());
}

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

const home = summary(1, "Fronde");
const clear: ServerMsg = { type: "threads", threads: [home] };
const pending: ServerMsg = {
  type: "threads",
  threads: [home, summary(2, "Budget", "11:00", { open_requests: 1 })],
};
const copy = () => screen.queryByRole("button", { name: "Copier l’exemple" });

describe("a first task on the empty home thread", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", vi.fn());
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    document.cookie = "fronde_peer_name=; Path=/; Max-Age=0";
  });

  it("keeps the conversation list beside the first thread in full mode", async () => {
    await open();
    const list = () => screen.queryByRole("navigation", { name: "Conversations" });
    expect(list()).toBeNull();
    await receive(hello(1, "main", 0), clear);
    const sidebar = screen.getByRole("navigation", { name: "Conversations" });
    expect(within(sidebar).getByRole("link", { current: "page" }).getAttribute("href")).toBe("/");
    const create = screen.getByRole("link", { name: "Nouvelle conversation" });
    expect(sidebar.contains(create)).toBe(true);
    expect(create.getAttribute("href")).toBe("/new");
    const box = screen.getByRole("textbox", { name: "Message" });
    await userEvent.type(box, "Brouillon");
    await receive(pending);
    expect(list()).toBe(sidebar);
    expect(screen.getByDisplayValue("Brouillon")).toBe(box);
    expect(document.activeElement).toBe(box);
  });

  it.each([
    ["fr", true, "Copier l’exemple", /vélo.*samedi.*livres.*vendredi/i, /colle-le/i, "Vérifier mes connexions"],
    ["en", false, "Copy example", /bike.*Saturday.*books.*Friday/i, /paste it/i, "Check my connections"],
  ] as const)("copies only the displayed example by keyboard, without changing the draft (%s)", async (
    language, simple, button, example, confirmation, link,
  ) => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
    if (simple) document.cookie = "fronde_peer_name=portable; Path=/";
    const person = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText");
    await open();
    expect(screen.queryByRole("button", { name: button })).toBeNull();
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple }, clear);
    const panel = within(screen.getByRole("region"));
    const prompt = panel.getByText(example).textContent;
    expect(screen.getByRole("list", { name: "Conversation" }).textContent).toBe("");
    expect(write).not.toHaveBeenCalled();
    await person.type(screen.getByRole("textbox", { name: "Message" }), "My own draft");
    panel.getByRole("button", { name: button }).focus();
    await person.keyboard("{Enter}");
    expect(write).toHaveBeenCalledExactlyOnceWith(prompt);
    expect(await panel.findByText(confirmation)).toBeTruthy();
    expect(panel.getByRole("link", { name: link }).getAttribute("href")).toBe("/connections");
    expect(screen.getByDisplayValue("My own draft")).toBeTruthy();
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    await receive(user(1, "Other device"));
    expect(screen.queryByRole("button", { name: button })).toBeNull();
  });

  it("keeps the text available for manual copying when clipboard access fails", async () => {
    const person = userEvent.setup();
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("denied"));
    await open();
    await receive(hello(1, "main", 0), clear);
    await person.click(screen.getByRole("button", { name: "Copier l’exemple" }));
    expect(await screen.findByText(/sélectionne le texte/i)).toBeTruthy();
    expect(screen.getByText(/vélo.*samedi/i)).toBeTruthy();
    expect(FakeSocket.last().sent).toHaveLength(1);
  });

  it("does not claim the new example was copied after a language change", async () => {
    const person = userEvent.setup();
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    await receive(hello(1, "main", 0), clear);
    await person.click(screen.getByRole("button", { name: "Copier l’exemple" }));
    expect(await screen.findByText(/Exemple copié/)).toBeTruthy();
    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("button", { name: "Copy example" })).toBeTruthy();
    expect(screen.queryByText(/Example copied/)).toBeNull();
  });

  it.each(["initial connection", "same-node reconnect"])("waits for the pending request list on %s", async (phase) => {
    document.cookie = "fronde_peer_name=portable; Path=/";
    await open();
    const greeting = { type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: true } as const;
    if (phase === "same-node reconnect") {
      await receive(greeting, clear);
      expect(copy()).toBeTruthy();
      const old = FakeSocket.last();
      vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
      await act(async () => {
        old.drop(1006);
        document.dispatchEvent(new Event("visibilitychange"));
      });
      expect(FakeSocket.last()).not.toBe(old);
      await act(async () => FakeSocket.last().open());
    }
    await receive(greeting);
    expect(copy()).toBeNull();
    await receive(pending);
    expect(screen.getByRole("link", { name: "Budget (1)" })).toBeTruthy();
    expect(copy()).toBeNull();
    await receive(clear);
    expect(copy()).toBeTruthy();
  });

  it("does not infer an idle home from a missing summary or a request not yet in the log", async () => {
    await open();
    await receive(hello(1, "main", 0), { type: "threads", threads: [] });
    expect(copy()).toBeNull();
    await receive({ type: "threads", threads: [{ ...home, open_requests: 1 }] });
    expect(copy()).toBeNull();
    await receive({ type: "threads", threads: [{ ...home, status: "running" }] });
    expect(copy()).toBeNull();
    await receive(clear);
    expect(copy()).toBeTruthy();
  });

  it("does not make the owner wait for the list to send their own message", async () => {
    await open();
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "My task{Enter}");
    expect(FakeSocket.last().sent.at(-1)).toMatchObject({ type: "send", text: "My task", thread: 1 });
    await receive(clear);
    expect(copy()).toBeNull();
  });

  it("steps aside during a send, before its entry has arrived", async () => {
    await open();
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true }, clear);
    expect(copy()).toBeTruthy();
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Hello{Enter}");
    expect(await screen.findByText(/Envoi du message/)).toBeTruthy();
    expect(copy()).toBeNull();
  });

  it("does not mistake replay or subsequent log replacement for a first chat", async () => {
    await open();
    await receive(hello(1, "main", 1), clear);
    expect(copy()).toBeNull();
    await receive(user(1, "Saved message"));
    expect(copy()).toBeNull();
    await receive(hello(1, "replacement", 0), hello(1, "replacement", 0), clear);
    expect(copy()).toBeNull();
  });

  it("withdraws the example on disconnect", async () => {
    await open();
    await receive(hello(1, "main", 0), clear);
    expect(copy()).toBeTruthy();
    await act(async () => FakeSocket.last().drop(1006));
    expect(await screen.findByText("Reconnexion…")).toBeTruthy();
    expect(copy()).toBeNull();
  });

  it.each([["/new", 1], ["/t/2", 2]] as const)("leaves %s alone", async (path, id) => {
    if (path === "/new") vi.mocked(fetch).mockResolvedValueOnce(Response.json({ peers: [], links: [], can_open: true }));
    await open(path);
    await receive(hello(id, "other", 0), { type: "threads", threads: [summary(id, "Other")] });
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();
    expect(copy()).toBeNull();
  });
});
