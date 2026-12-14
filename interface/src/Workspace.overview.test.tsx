import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg, ThreadSummary } from "./protocol/generated";
import { navigate } from "./router";
import { summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

const log = "6a4d5ae78ae842a69d6208fe21071ab1";
const hello = { type: "hello", thread: 2, log_id: log, last_seq: 0 } as const;
const project = summary(2, "Projet");
const child = summary(3, "Tests", "10:00", { parent: 2, status: "running" });
const list = (...threads: ThreadSummary[]): ServerMsg => ({ type: "threads", threads });
const title = () => within(screen.getByRole("banner"));
const actions = (name: string | RegExp = /^Actions :/) => title().getByRole("button", { name });
const overview = "Aperçu de la conversation";
const toggle = () => title().getByRole("button", { name: overview });
const region = () => title().queryByRole("region", { name: overview });

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

async function start(...messages: ServerMsg[]) {
  history.pushState(null, "", "/t/2");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive(...messages);
}

describe("the developer conversation overview", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", vi.fn(async () => Response.json({ project: false, turns: [] })));
  });
  afterEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("adds nothing to simple mode, new conversations or sidebar actions", async () => {
    await start({ ...hello, simple: true }, list(project, child));
    expect(title().queryByRole("button", { name: /^Actions :/ })).toBeNull();
    await act(async () => navigate({ view: "thread", id: 3 }));
    await receive({ ...hello, thread: 3, simple: false }, list(project, child));
    await act(async () => navigate({ view: "new" }));
    expect(title().queryByRole("button", { name: /^Actions :/ })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Actions : Projet" }));
    expect(screen.queryByRole("button", { name: overview })).toBeNull();
  });

  it("opens on demand, names direct children and handles both levels of Escape without a request", async () => {
    await start(hello, list(project, child,
      summary(4, "Réponse", "09:00", { parent: 2, open_requests: 1 }),
      summary(5, "Audit", "12:00", { parent: 2, status: "failed" }),
      summary(6, "Ancien", "08:00", { parent: 2, status: "done" }),
      summary(7, "Petit-enfant", "13:00", { parent: 3, open_requests: 1 }),
    ));
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box, "brouillon");
    actions().focus();
    await userEvent.keyboard("{Enter}{Tab}");
    expect(document.activeElement).toBe(toggle());
    expect(toggle().getAttribute("aria-expanded")).toBe("false");
    expect(region()).toBeNull();
    await userEvent.keyboard(" ");
    const panel = region()!;
    expect(toggle().getAttribute("aria-expanded")).toBe("true");
    expect(toggle().getAttribute("aria-controls")).toBe(panel.id);
    expect(document.activeElement).toBe(toggle());
    const links = within(panel).getAllByRole("link");
    expect(links.map((link) => link.getAttribute("href"))).toEqual(["/t/4", "/t/3", "/t/5", "/threads"]);
    expect(within(panel).getByRole("link", { name: /Réponse Attend ta réponse/ })).toBe(links[0]);
    expect(within(panel).getByRole("link", { name: /Tests En cours/ })).toBe(links[1]);
    expect(within(panel).getByRole("link", { name: /Audit Échec/ })).toBe(links[2]);
    await userEvent.tab();
    expect(document.activeElement).toBe(links[0]);
    await userEvent.keyboard("{Escape}");
    expect(region()).toBeNull();
    expect(document.activeElement).toBe(toggle());
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(document.activeElement).toBe(actions()));
    expect(actions().getAttribute("aria-expanded")).toBe("false");
    expect(box.value).toBe("brouillon");
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 2, last_seq: 0 }]);
  });

  it("opens only the existing Changes panel for the confirmed log, then returns focus", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await start({ ...hello, last_seq: 1 }, list(project));
    await userEvent.click(actions("Actions: Projet"));
    expect(title().queryByRole("button", { name: "Conversation overview" })).toBeNull();
    await receive(user(1, "Go"));
    await userEvent.click(title().getByRole("button", { name: "Conversation overview" }));
    const changes = title().getByRole("button", { name: "Changes" });
    expect(fetch).not.toHaveBeenCalled();
    // A closing socket has not yet redrawn the button.
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    fireEvent.click(changes);
    expect(fetch).not.toHaveBeenCalled();
    FakeSocket.last().readyState = FakeSocket.OPEN;
    await userEvent.click(changes);
    expect(await screen.findByText(/Aucun projet Git/)).toBeTruthy();
    expect(fetch).toHaveBeenCalledExactlyOnceWith("/ws/files/2/changes?log_id=" + log, expect.anything());
    expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Changes", selected: true }));
    await userEvent.click(screen.getByRole("button", { name: "Close panel" }));
    expect(document.activeElement).toBe(actions("Actions: Projet"));
  });

  it("offers no shortcut without a log or during a pending model receipt", async () => {
    await start({ ...hello, log_id: "" }, list(project));
    await userEvent.click(actions());
    expect(title().queryByRole("button", { name: overview })).toBeNull();
    await userEvent.keyboard("{Escape}");
    await act(async () => navigate({ view: "thread", id: 3 }));
    await receive({ ...hello, thread: 3 }, {
      type: "threads",
      threads: [{ ...child, status: "idle", model: "small", can_choose_model: true }],
      providers: [{
        id: "claude",
        name: "Claude",
        models: [{ id: "small", name: "Small" }, { id: "large", name: "Large" }],
      }],
    });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Go{Enter}");
    await screen.findByText("Envoi du message…");
    await userEvent.click(actions());
    expect(title().queryByRole("button", { name: overview })).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("omits unavailable actions and returns focus if the focused child or the whole entry disappears", async () => {
    await start({ ...hello, no_sign_in: true }, list(project, child));
    await userEvent.click(actions());
    await userEvent.click(toggle());
    expect(title().queryByRole("button", { name: "Modifications" })).toBeNull();
    const link = within(region()!).getByRole("link");
    link.focus();
    await receive(list(project, child, summary(5, "Autre", "09:00", { parent: 2 })));
    expect(document.activeElement).toBe(link);
    await receive(list(project, summary(5, "Autre", "09:00", { parent: 2 })));
    expect(document.activeElement).toBe(toggle());
    await receive(list(project));
    expect(title().queryByRole("button", { name: overview })).toBeNull();
    expect(document.activeElement).toBe(actions());
    expect(fetch).not.toHaveBeenCalled();
  });

  it("reads a fresh list when expanding before a redraw and stays closed on a closing socket", async () => {
    await start(hello, list(project, child));
    await userEvent.click(actions());
    const button = toggle();
    const newer = summary(4, "Nouvelle", "11:00", { parent: 2 });
    act(() => {
      FakeSocket.last().receive(list(project, { ...child, archived: true }, newer));
      fireEvent.click(button);
    });
    expect(within(region()!).getByRole("link").getAttribute("href")).toBe("/t/4");
    fireEvent.click(button);
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    fireEvent.click(button);
    expect(region()).toBeNull();
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(fetch).not.toHaveBeenCalled();
  });

  it("does not follow a child archived between the server update and the next draw", async () => {
    await start(hello, list(project, child));
    await userEvent.click(actions());
    await userEvent.click(toggle());
    const link = within(region()!).getByRole("link");
    link.focus();
    act(() => {
      FakeSocket.last().receive(list(project, { ...child, archived: true }));
      fireEvent.click(link);
    });
    expect(location.pathname).toBe("/t/2");
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 2, last_seq: 0 }]);
    await waitFor(() => expect(document.activeElement).toBe(toggle()));
  });

  it("cancels stale modified clicks and overflow, without intercepting native clicks on valid links", async () => {
    const others = [4, 5, 6].map((id) => summary(id, String(id), "09:00", { parent: 2 }));
    await start(hello, list(project, child, ...others));
    await userEvent.click(actions());
    await userEvent.click(toggle());
    const links = within(region()!).getAllByRole("link");
    const link = links[0]!;
    const more = links[3]!;
    // Observe the browser default after React, without letting jsdom follow the URL.
    const followed: string[] = [];
    const native = (event: Event) => {
      if (!event.defaultPrevented) followed.push(event.type);
      event.preventDefault();
    };
    window.addEventListener("click", native);
    window.addEventListener("auxclick", native);
    try {
      const middle = () => fireEvent(link, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }));
      fireEvent.click(link, { ctrlKey: true });
      middle();
      expect(followed).toEqual(["click", "auxclick"]);
      followed.length = 0;
      act(() => {
        FakeSocket.last().receive(list(project, { ...child, parent: 4 }, ...others));
        expect(fireEvent.click(link, { metaKey: true })).toBe(false);
        expect(middle()).toBe(false);
        fireEvent.click(more);
      });
      expect(followed).toEqual([]);
      expect(location.pathname).toBe("/t/2");
    } finally {
      window.removeEventListener("click", native);
      window.removeEventListener("auxclick", native);
    }
  });

  it("does not follow an old link when the socket has closed before its close event", async () => {
    await start(hello, list(project, child));
    await userEvent.click(actions());
    await userEvent.click(toggle());
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    fireEvent.click(within(region()!).getByRole("link"));
    expect(location.pathname).toBe("/t/2");
  });

  it("never revives an open overview or stale children after a socket or thread change", async () => {
    await start(hello, list(project, child));
    const draft = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(draft(), "brouillon");
    await userEvent.click(actions());
    await userEvent.click(toggle());
    const old = FakeSocket.last();
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    await act(async () => {
      old.drop(1006);
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(region()).toBeNull();
    expect(FakeSocket.last()).not.toBe(old);
    await act(async () => FakeSocket.last().open());
    await receive(hello);
    await act(async () => old.receive(list(project, child)));
    expect(title().queryByRole("button", { name: overview })).toBeNull();
    const newer = summary(4, "Nouvelle", "11:00", { parent: 2, status: "done" });
    await receive(list(project, newer));
    expect(toggle().getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(toggle());
    const link = within(region()!).getByRole("link");
    expect(link.getAttribute("href")).toBe("/t/4");
    await userEvent.click(link);
    expect(location.pathname).toBe("/t/4");
    expect(draft().value).toBe("");
    expect(region()).toBeNull();
    await userEvent.click(actions());
    expect(title().queryByRole("button", { name: overview })).toBeNull();
    await receive({ ...hello, thread: 4 }, list(project, newer));
    expect(toggle().getAttribute("aria-expanded")).toBe("false");
    await act(async () => navigate({ view: "thread", id: 2 }));
    await receive(hello, list(project, newer));
    expect(draft().value).toBe("brouillon");
    expect(region()).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    expect(FakeSocket.all).toHaveLength(2);
  });
});
