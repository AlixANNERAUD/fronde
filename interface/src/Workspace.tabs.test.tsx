import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { Workspace } from "./pages/Workspace";
import { CLOSE_SIGNED_OUT } from "./protocol/generated";
import { Session } from "./session";
import "./components/files/CodeViewer";
import { navigate } from "./router";
import { assistant, ended, summary } from "./test-messages";
import { FakeSocket } from "./test-socket";

const load = vi.fn(async (address: string, _init?: RequestInit) => {
  const url = new URL(address, "http://node.test");
  const path = url.searchParams.get("path") ?? "";
  if (url.pathname === "/ws/files/1") {
    const names = path ? ["report.md"] : ["src", "report.md", "main.rs", "extra.md", "fourth.md", "Fichiers"];
    const entries = names.map(name => ({ name, kind: name === "src" ? "folder" : "file", size: 12 }));
    return Response.json({ root: "/agent", entries, truncated: false });
  }
  if (url.pathname === "/ws/files/1/raw") {
    return new Response("# " + path + "\n\n[Notes](refs/list.md)", { headers: { "content-type": "text/plain" } });
  }
  return new Response(null, { status: 404 });
});

const stops: (() => void)[] = [];
function connect(...messages: Parameters<FakeSocket["receive"]>[0][]) {
  const session = new Session({ thread: 1, url: "ws://node.test/ws", onCreated: vi.fn(), onSignedOut: vi.fn() });
  stops.push(session.start());
  FakeSocket.last().open();
  FakeSocket.last().receive({ type: "hello", thread: 1, user: "same", log_id: "main", last_seq: 0 });
  for (const message of messages) FakeSocket.last().receive(message);
  return <Workspace place={{ view: "thread", id: 1 }} session={session} />;
}

async function open(simple = false) {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => {
    const socket = FakeSocket.last();
    socket.open();
    socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple });
  });
  await userEvent.click(await screen.findByRole("button", { name: /^(Fichiers|Files)$/ }));
  await screen.findByText("report.md");
}

const tab = (name: string) => screen.getByRole("tab", { name });
const pin = (path: string) => userEvent.click(screen.getAllByRole("button", { name: "Ouvrir dans un onglet" })
  .find(button => button.getAttribute("aria-description") === path)!);
const reads = () => load.mock.calls.map(([url]) => url).filter(url => url.includes("/raw?"));

describe("temporary file tabs", () => {
  beforeEach(() => {
    FakeSocket.install();
    load.mockReset();
    vi.stubGlobal("fetch", load);
  });
  afterEach(() => {
    while (stops.length) stops.pop()!();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    localStorage.removeItem("fronde.ui.language");
  });

  it("moves keyboard focus into Files when its header shortcut switches an open panel", async () => {
    await open();
    await pin("report.md");
    const pinned = tab("report.md");
    const shortcut = screen.getByRole("button", { name: "Fichiers" });
    shortcut.focus();
    await userEvent.keyboard("{Enter}");
    expect(tab("Fichiers").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(tab("Fichiers"));
    await userEvent.keyboard("{ArrowRight}");
    expect(document.activeElement).toBe(pinned);
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(shortcut);
  });

  it("does not take focus back from a draft when the open panel finishes switching to Files", async () => {
    await open();
    await pin("report.md");
    const shortcut = screen.getByRole("button", { name: "Fichiers" });
    const draft = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
    await userEvent.type(draft, "keep this text");
    draft.setSelectionRange(5, 9, "backward");
    act(() => {
      fireEvent.click(shortcut);
      draft.focus();
    });
    expect(tab("Fichiers").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(draft);
    expect([draft.value, draft.selectionStart, draft.selectionEnd, draft.selectionDirection])
      .toEqual(["keep this text", 5, 9, "backward"]);
  });

  it.each([
    [401, "Reconnecte-toi pour voir le fichier.", "Sign in again to view the file."],
    [403, "Ce fichier ne peut pas être ouvert (lien vers l’extérieur ou fichier spécial).",
      "This file can’t be opened (link outside the folder or special file)."],
    [404, "Fichier introuvable.", "File not found."],
    [413, "Fichier trop volumineux pour l’aperçu : télécharge-le.", "This file is too large to preview. Download it instead."],
    [500, "Impossible de lire le fichier.", "Couldn’t read the file."],
    [0, "Impossible de lire le fichier.", "Couldn’t read the file."],
    [200, "Pas d’aperçu pour ce type de fichier.", "No preview available for this file type."],
  ] as const)("switches language during and after a file request without reading it again (%s)", async (status, fr, en) => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    let finish!: () => void;
    load.mockClear().mockImplementationOnce(async () => {
      await new Promise<void>(resolve => { finish = resolve; });
      if (!status) throw new TypeError("Private details");
      return new Response("Private details", { status, headers: { "content-type": "application/octet-stream" } });
    });
    if (status === 413) await pin("report.md");
    else await userEvent.click(screen.getByText("report.md"));
    const preview = within(screen.getByRole("group", { name: "report.md" }));
    expect(preview.getByRole("status").textContent).toBe("Chargement…");
    languages.mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(preview.getByRole("status").textContent).toBe("Loading…");
    expect(load.mock.calls[0]?.[1]?.signal?.aborted).toBe(false);
    await act(async () => finish());
    expect(preview.getByRole("status").textContent).toBe(en);
    expect(document.body.textContent).not.toContain("Private details");
    const link = preview.queryByRole("link");
    if (status === 200 || status === 413) {
      expect(link?.textContent).toBe("Download report.md");
      expect(link?.getAttribute("href")).toBe("/ws/files/1/raw?path=report.md&download=1");
      expect(link?.getAttribute("download")).toBe("report.md");
      link?.focus();
    } else expect(link).toBeNull();
    languages.mockReturnValue(["fr"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(preview.getByRole("status").textContent).toBe(fr);
    expect(preview.queryByRole("link")).toBe(link);
    if (link) {
      expect(link.textContent).toBe("Télécharger report.md");
      expect(document.activeElement).toBe(link);
    }
    expect(load.mock.calls.map(([url]) => url)).toEqual(["/ws/files/1/raw?path=report.md"]);
  });

  it("keeps independent views for duplicate names, focuses an existing tab, and closes to a neighbour", async () => {
    await open();
    await pin("report.md");
    expect(document.activeElement).toBe(tab("report.md"));
    await userEvent.click(await screen.findByRole("button", { name: "Source" }));
    await screen.findByRole("textbox", { name: "report.md" });
    await userEvent.click(tab("Fichiers"));
    await userEvent.click(screen.getByRole("button", { name: "src" }));
    await pin("src/report.md");
    expect(document.activeElement).toBe(tab("src/report.md"));
    await screen.findByRole("heading", { name: "src/report.md", level: 1 });
    await userEvent.click(tab("Fichiers"));
    await pin("report.md");
    expect(document.activeElement).toBe(tab("report.md"));
    expect(screen.getByRole("button", { name: "Source", pressed: true })).toBeTruthy();
    expect(reads()).toEqual(["/ws/files/1/raw?path=report.md", "/ws/files/1/raw?path=src%2Freport.md"]);
    await userEvent.keyboard("{ArrowRight}");
    expect(document.activeElement).toBe(tab("src/report.md"));
    expect(tab("report.md").getAttribute("aria-selected")).toBe("true");
    await userEvent.keyboard("{Enter}");
    expect(screen.getByRole("heading", { name: "src/report.md", level: 1 })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Fermer l’onglet src/report.md" }));
    expect(document.activeElement).toBe(tab("report.md"));
    await userEvent.keyboard("{Delete}");
    expect(document.activeElement).toBe(tab("Fichiers"));
    expect(screen.getAllByRole("tab").map(item => item.textContent)).toEqual(["Fichiers", "Modifications", "Pull requests"]);
    expect(screen.getByRole("button", { name: "src" }).getAttribute("aria-expanded")).toBe("true");
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fichiers" }));
  });

  it("opens a chat link in its own tab from the preview and reuses that tab without reloading", async () => {
    render(connect(assistant(1, "[Open report](src/report.md)"), ended(2)));
    await userEvent.click(await screen.findByRole("button", { name: "Open report" }));
    await screen.findByRole("heading", { name: "src/report.md", level: 1 });
    expect(tab("Fichiers").getAttribute("aria-selected")).toBe("true");
    const add = screen.getByRole("button", { name: "Ouvrir dans un onglet" });
    expect(add.getAttribute("aria-description")).toBe("src/report.md");
    add.focus();
    await userEvent.keyboard("{Enter}");
    const pinned = tab("report.md");
    expect(document.activeElement).toBe(pinned);
    expect(pinned.title).toBe("src/report.md");
    expect(screen.queryByRole("button", { name: "Ouvrir dans un onglet" })).toBeNull();
    await userEvent.click(await screen.findByRole("button", { name: "Source" }));
    await screen.findByRole("textbox", { name: "report.md" });

    await userEvent.click(tab("Fichiers"));
    expect(screen.getByRole("heading", { name: "src/report.md", level: 1 })).toBeTruthy();
    load.mockClear();
    await userEvent.click(screen.getByRole("button", { name: "Ouvrir dans un onglet" }));
    expect(tab("report.md")).toBe(pinned);
    expect(document.activeElement).toBe(pinned);
    expect(screen.getByRole("button", { name: "Source", pressed: true })).toBeTruthy();
    expect(load).not.toHaveBeenCalled();
  });

  it("does not fetch or resolve a Markdown link for an inactive file when a turn ends", async () => {
    await open();
    await pin("report.md");
    await screen.findByRole("heading", { level: 1, name: "report.md" });
    await waitFor(() => expect(load.mock.calls.some(([url]) => url.endsWith("?path=refs"))).toBe(true));
    await userEvent.click(tab("Fichiers"));
    await pin("main.rs");
    await screen.findByRole("textbox", { name: "main.rs" });
    load.mockClear();
    await act(async () => {
      FakeSocket.last().receive(assistant(1, "OK"));
      FakeSocket.last().receive(ended(2));
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    expect(load).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Actualiser" }));
    await screen.findByRole("textbox", { name: "main.rs" });
    expect(load.mock.calls.map(([url]) => url)).toEqual(["/ws/files/1/raw?path=main.rs"]);
  });

  it("leaves files alone in simple mode", async () => {
    await open(true);
    expect(screen.queryByRole("button", { name: "Ouvrir dans un onglet" })).toBeNull();
    await userEvent.click(screen.getByText("report.md"));
    await screen.findByRole("heading", { name: "report.md", level: 1 });
    expect(screen.queryByRole("button", { name: "Ouvrir dans un onglet" })).toBeNull();
    expect(screen.getAllByRole("tab")).toEqual([tab("Fichiers")]);
  });

  it("distinguishes a file named like a built-in tab from the viewer itself", async () => {
    await open();
    await pin("Fichiers");
    expect(document.activeElement).toBe(tab("./Fichiers"));
    await userEvent.click(tab("Fichiers"));
    expect(screen.getByRole("heading", { name: "Dossier de travail" })).toBeTruthy();
  });

  it("restores a source search without stealing focus", async () => {
    await open();
    await pin("main.rs");
    const code = await screen.findByRole("textbox", { name: "main.rs" });
    code.focus();
    await userEvent.keyboard("{Control>}f{/Control}");
    const query = () => screen.getByRole<HTMLInputElement>("textbox", { name: "Rechercher" });
    await userEvent.type(query(), "main");
    expect(query().value).toBe("main");
    await userEvent.click(tab("Fichiers"));
    await userEvent.click(tab("main.rs"));
    expect(query().value).toBe("main");
    expect(document.activeElement).toBe(tab("main.rs"));
  });

  it("limits simultaneous snapshots without evicting any, and lets Delete close an inactive tab", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    await open();
    const action = (path: string) => screen.getAllByRole<HTMLButtonElement>("button", { name: "Open in tab" })
      .find(button => button.getAttribute("aria-description") === path)!;
    for (const path of ["report.md", "main.rs", "extra.md"]) {
      await userEvent.click(action(path));
      await userEvent.click(tab("Files"));
    }
    expect(action("fourth.md").disabled).toBe(true);
    expect(action("main.rs").disabled).toBe(false);
    await userEvent.click(screen.getByText("fourth.md"));
    await screen.findByRole("heading", { name: "fourth.md", level: 1 });
    const add = screen.getByRole<HTMLButtonElement>("button", { name: "Open in tab" });
    expect(add.disabled).toBe(true);
    const limit = "Close a file tab to open another one.";
    expect(screen.getAllByRole("status").map(item => item.textContent)).toContain(limit);
    const before = screen.getAllByRole("tab");
    await userEvent.click(add);
    expect(screen.getAllByRole("tab")).toEqual(before);
    expect(reads()).toHaveLength(4);
    await userEvent.click(screen.getByRole("button", { name: "Back to list" }));
    await userEvent.click(screen.getByRole("button", { name: /^report\.md/ }));
    await screen.findByRole("heading", { name: "report.md", level: 1 });
    expect(screen.queryByText(limit)).toBeNull();
    await userEvent.click(action("report.md"));
    expect(document.activeElement).toBe(tab("report.md"));
    await userEvent.keyboard("{ArrowRight}{Delete}");
    expect(screen.queryByRole("tab", { name: "main.rs" })).toBeNull();
    expect(document.activeElement).toBe(tab("report.md"));
    await userEvent.click(tab("Files"));
    await userEvent.click(screen.getByRole("button", { name: "Back to list" }));
    await userEvent.click(action("fourth.md"));
    expect(document.activeElement).toBe(tab("fourth.md"));
    expect(reads()).toHaveLength(6);
  });

  it.each(["pinned", "ordinary", "closed", "diff"])("retires the %s file on an identical-looking new session", async mode => {
    const page = render(connect());
    const files = screen.getByRole("button", { name: "Fichiers" });
    await userEvent.click(files);
    if (mode === "diff") {
      const turn = { seq: 1, files: 1, additions: 1, deletions: 1, partial: false };
      const file = { path: "report.md", change: "modified", patch: "@@ -1 +1 @@\n-A\n+B\n", additions: 1, deletions: 1 };
      load.mockResolvedValueOnce(Response.json({ project: true, turns: [turn] }))
        .mockResolvedValueOnce(Response.json({ ...turn, files: [file] }));
      await userEvent.click(tab("Modifications"));
      await screen.findByText("report.md");
    } else {
      if (mode === "pinned") await pin("report.md");
      else await userEvent.click(await screen.findByText("report.md"));
      await screen.findByRole("heading", { name: "report.md", level: 1 });
      if (mode === "closed") await userEvent.keyboard("{Escape}");
    }
    load.mockClear();
    load.mockResolvedValueOnce(Response.json({ root: "/new", entries: [], truncated: false }));
    page.rerender(connect());
    expect(document.body.innerHTML).not.toContain("report.md");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(load).not.toHaveBeenCalled();
    await userEvent.click(files);
    await screen.findByText("Dossier vide.");
    expect(load).toHaveBeenCalledTimes(1);
    expect(load.mock.calls[0]?.[0]).toBe("/ws/files/1?path=");
    expect(document.body.innerHTML).not.toContain("report.md");
  });

  it("keeps the Files button focusable but inert while sign-in is pending", async () => {
    render(connect());
    const files = screen.getByRole("button", { name: "Fichiers" });
    await userEvent.click(files);
    await pin("report.md");
    load.mockClear();
    act(() => FakeSocket.last().drop(CLOSE_SIGNED_OUT));
    expect(document.activeElement).toBe(files);
    expect(files.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(files);
    await userEvent.keyboard("{Enter} ");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(load).not.toHaveBeenCalled();
  });

  it.each([false, true])("waits for the new conversation and verifies its Markdown links again (simple: %s)", async simple => {
    const hello = { type: "hello", thread: 1, log_id: "main", user: "same", simple } as const;
    history.pushState(null, "", "/");
    render(<App />);
    const prior = FakeSocket.last();
    await act(async () => {
      prior.open();
      prior.receive({ ...hello, last_seq: 0 });
      prior.receive(assistant(1, "[Open report](src/report.md)"));
      prior.receive(ended(2));
    });
    const link = () => screen.queryByRole("button", { name: "Open report" });
    const files = screen.getByRole("button", { name: "Fichiers" });
    await waitFor(() => expect(link()).toBeTruthy());
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    const redraw = (action: () => void) => act(async () => {
      action();
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    let finish!: (response: Response) => void;
    load.mockClear().mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    try {
      await redraw(() => prior.drop(1006));
      await redraw(() => document.dispatchEvent(new Event("visibilitychange")));
      const next = FakeSocket.last();
      expect(next).not.toBe(prior);
      await redraw(() => next.open());
      const checkWaiting = () => {
        expect(link()).toBeNull();
        fireEvent.click(files);
        expect(screen.queryByRole("dialog")).toBeNull();
        expect(load).not.toHaveBeenCalled();
      };
      checkWaiting();
      await redraw(() => next.receive({ ...hello, last_seq: 2 }));
      checkWaiting();
      await redraw(() => next.receive({ type: "threads", threads: [summary(2, "Other")] }));
      checkWaiting();
      await redraw(() => next.receive({ type: "threads", threads: [summary(1, "Main")] }));
      expect(load.mock.calls.map(([url]) => url)).toEqual(["/ws/files/1?path=src"]);
      expect(files.getAttribute("aria-disabled")).not.toBe("true");
      expect(link()).toBeNull();
      await act(async () => finish(Response.json({
        root: "/new", entries: [{ name: "report.md", kind: "file", size: 12 }], truncated: false,
      })));
      expect(reads()).toEqual([]);
      await userEvent.click(link()!);
      expect(reads()).toEqual(["/ws/files/1/raw?path=src%2Freport.md"]);
    } finally {
      visibility.mockRestore();
    }
  });

  it.each(["closing", "closed"])("does not continue resolving an old absolute path on a %s socket", async state => {
    let finish!: (response: Response) => void;
    load.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    render(connect(assistant(1, "[Open report](/agent/src/report.md)")));
    const socket = FakeSocket.last();
    await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
    if (state === "closed") act(() => socket.drop(CLOSE_SIGNED_OUT));
    else socket.readyState = FakeSocket.CLOSED;
    await act(async () => finish(Response.json({ root: "/agent", entries: [], truncated: false })));
    expect(load.mock.calls.map(([url]) => url)).toEqual(["/ws/files/1?path="]);
  });

  it.each(["Pull requests", "Modifications"])("never falls back from %s to Files when simple mode replaces it", async name => {
    await open();
    await userEvent.click(tab(name));
    load.mockClear();
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    try {
      act(() => FakeSocket.last().drop(1006));
      await act(async () => {
        document.dispatchEvent(new Event("visibilitychange"));
        FakeSocket.last().open();
      });
      await act(async () => {
        FakeSocket.last().receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: true });
        FakeSocket.last().receive({ type: "threads", threads: [summary(1, "Main")] });
        await new Promise(resolve => setTimeout(resolve, 25));
      });
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(load).not.toHaveBeenCalled();
    } finally {
      visibility.mockRestore();
    }
  });

  it.each(["prior click", "open file", "before redraw"])("retires file access on even a brief removal: %s", async mode => {
    await open();
    const button = screen.getByText("report.md");
    if (mode !== "prior click") {
      await userEvent.click(button);
      await screen.findByRole("heading", { name: "report.md", level: 1 });
    }
    load.mockClear();
    const list = (id: number) => FakeSocket.last().receive({ type: "threads", threads: [summary(id, "Main")] });
    await act(async () => {
      list(2);
      if (mode === "open file") await new Promise(resolve => setTimeout(resolve, 25));
      list(1);
      if (mode === "prior click") fireEvent.click(button);
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    expect(load).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it.each(["disconnect", "removal"])("ignores a preview tab click before redraw on %s", async change => {
    await open();
    await userEvent.click(screen.getByText("report.md"));
    await screen.findByRole("heading", { name: "report.md", level: 1 });
    const add = screen.getByRole("button", { name: "Ouvrir dans un onglet" });
    load.mockClear();
    await act(async () => {
      const socket = FakeSocket.last();
      if (change === "disconnect") socket.drop(1006);
      else socket.receive({ type: "threads", threads: [summary(2, "Other")] });
      fireEvent.click(add);
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(load).not.toHaveBeenCalled();
  });

  it("does not start a tab from a socket that is closing before the redraw", async () => {
    await open();
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    await pin("report.md");
    expect(reads()).toEqual([]);
    expect(screen.queryByRole("tab", { name: "report.md" })).toBeNull();
  });

  it("does not refresh or display a late result while the socket closes", async () => {
    await open();
    let finish!: (response: Response) => void;
    load.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    await pin("report.md");
    const refresh = screen.getByRole("button", { name: "Actualiser" });
    FakeSocket.last().readyState = FakeSocket.CLOSED;
    await act(async () => finish(new Response("# Previous report", { headers: { "content-type": "text/plain" } })));
    expect(screen.queryByText("Previous report")).toBeNull();
    fireEvent.click(refresh);
    expect(reads()).toHaveLength(1);
  });

  it("discards a pending response and any off-screen tabs before the next hello replays", async () => {
    await open();
    await pin("report.md");
    await screen.findByRole("heading", { name: "report.md", level: 1 });
    await userEvent.click(tab("Fichiers"));
    let finish!: (response: Response) => void;
    load.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    await pin("main.rs");
    const signal = load.mock.calls.at(-1)?.[1]?.signal;
    await act(async () => FakeSocket.last().drop(1006));
    expect(signal?.aborted).toBe(true);
    await act(async () => finish(new Response("Old source")));
    expect(screen.queryByText("Old source")).toBeNull();
    expect(screen.queryByText("report.md", { selector: "h1" })).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("stops a late read when switching and does not steal focus on retry", async () => {
    await open();
    let finish!: (response: Response) => void;
    load.mockImplementationOnce(() => new Promise(resolve => { finish = resolve; }));
    await pin("main.rs");
    const signal = load.mock.calls.at(-1)?.[1]?.signal;
    await userEvent.click(tab("Fichiers"));
    expect(signal?.aborted).toBe(true);
    await act(async () => finish(new Response("other content")));
    const draft = screen.getByRole("textbox", { name: "Message" });
    fireEvent.click(tab("main.rs"));
    draft.focus();
    const code = await screen.findByRole("textbox", { name: "main.rs" });
    expect(code.textContent).toContain("# main.rs");
    expect(document.activeElement).toBe(draft);
  });

  it.each(["thread", "log", "owner", "panel"])("forgets the path across a %s boundary", async change => {
    await open();
    await pin("report.md");
    await screen.findByRole("heading", { name: "report.md", level: 1 });
    load.mockClear();
    if (change === "panel") {
      await userEvent.keyboard("{Escape}");
      await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    } else if (change === "thread") {
      act(() => navigate({ view: "thread", id: 2 }));
      await act(async () => FakeSocket.last().receive({ type: "hello", log_id: "next", thread: 2, last_seq: 0 }));
    } else {
      const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
      try {
        await act(async () => {
          FakeSocket.last().drop(1006);
          document.dispatchEvent(new Event("visibilitychange"));
          FakeSocket.last().open();
        });
      } finally {
        visibility.mockRestore();
      }
      expect(screen.queryByText("report.md", { selector: "h1" })).toBeNull();
      expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fichiers" }));
      await act(async () => FakeSocket.last().receive({
        type: "hello", log_id: change === "log" ? "other" : "main", thread: 1, last_seq: 2, user: "other",
      }));
      expect(reads()).toEqual([]);
      await act(async () => {
        FakeSocket.last().receive(assistant(1, "OK"));
        FakeSocket.last().receive(ended(2));
      });
    }
    if (change === "log" || change === "owner") await screen.findByText("OK");
    expect(screen.queryByRole("tab", { name: "report.md" })).toBeNull();
    expect(screen.queryByText("report.md", { selector: "h1" })).toBeNull();
    expect(reads()).toEqual([]);
  });
});
