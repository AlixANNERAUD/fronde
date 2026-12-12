import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import "./components/files/CodeViewer";
import { navigate } from "./router";
import { assistant, ended } from "./test-messages";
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
    vi.unstubAllGlobals();
    localStorage.removeItem("fronde.ui.language");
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
    await userEvent.click(action("report.md"));
    await userEvent.keyboard("{ArrowRight}{Delete}");
    expect(screen.queryByRole("tab", { name: "main.rs" })).toBeNull();
    expect(document.activeElement).toBe(tab("report.md"));
    await userEvent.click(tab("Files"));
    await userEvent.click(action("fourth.md"));
    expect(document.activeElement).toBe(tab("fourth.md"));
    expect(reads()).toHaveLength(4);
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
