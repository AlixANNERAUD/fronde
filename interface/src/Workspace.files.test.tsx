import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
// Loaded here: on a busy machine the viewer's first load would outlast a query's wait.
import "./components/files/CodeViewer";
import "./components/files/CsvTable";
import { quotedPassage, rangeText } from "./model/quote";
import type { FileEntry, FileKind } from "./protocol/generated";
import { assistant, ended, entry } from "./test-messages";
import { FakeSocket } from "./test-socket";

const ROOT = "/srv/fronde/agent";

const item = (name: string, kind: FileKind = "file"): FileEntry => ({
  name,
  kind,
  size: kind === "file" ? 12 : 0,
  modified: "2026-12-10T10:00:00Z",
});

const FOLDERS: Record<string, FileEntry[]> = {
  "": [item("notes", "folder"), item("chart.png"), item("secret", "link"), item("page.html"), item("data.csv")],
  notes: [item("budget.md"), item("main.rs")],
};

const BUDGET = [
  "## Résultat",
  "",
  "![Graphique](../chart.png)",
  "![Ailleurs](https://example.test/x.png)",
  "![Dehors](../../token)",
  "[Le code](main.rs)",
  "<img src=x onerror=alert(1)>",
].join("\n");

const FILES: Record<string, [type: string, body: string]> = {
  "notes/budget.md": ["text/plain; charset=utf-8", BUDGET],
  "notes/main.rs": ["text/plain; charset=utf-8", "fn main() {}"],
  "page.html": ["text/plain; charset=utf-8", "<script>alert(1)</script>"],
  "data.csv": ["text/plain; charset=utf-8", "Poste;Montant\nCourses;12\n"],
  "chart.png": ["image/png", "png"],
};

const load = vi.fn(async (address: string) => {
  const url = new URL(address, "http://node.test");
  const path = url.searchParams.get("path") ?? "";
  if (url.pathname === "/ws/files/1") {
    const entries = FOLDERS[path];
    if (!entries) return new Response(null, { status: 404 });
    return Response.json({ root: ROOT, entries, truncated: false });
  }
  expect(url.pathname).toBe("/ws/files/1/raw");
  const file = FILES[path];
  if (!file) return new Response(null, { status: 404 });
  return new Response(file[1], { headers: { "content-type": file[0] } });
});

async function open(...messages: Parameters<FakeSocket["receive"]>[0][]) {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => {
    const socket = FakeSocket.last();
    socket.open();
    socket.receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, simple: false });
    for (const message of messages) socket.receive(message);
  });
}

const panel = () => screen.getByRole("dialog", { name: "Panneau latéral" });

describe("files of the working folder", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", load);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("opens and closes the panel, and walks the tree", async () => {
    await open();
    const button = screen.getByRole("button", { name: "Fichiers" });
    await userEvent.click(button);

    const folder = await within(panel()).findByRole("button", { name: /notes/ });
    expect(within(panel()).queryByRole("button", { name: /secret/ })).toBeNull();
    expect(within(panel()).getByText("lien")).toBeTruthy();
    expect(folder.getAttribute("aria-expanded")).toBe("false");
    await userEvent.click(folder);
    expect(await within(panel()).findByRole("button", { name: /budget\.md/ })).toBeTruthy();
    await userEvent.click(folder);
    expect(within(panel()).queryByRole("button", { name: /budget\.md/ })).toBeNull();

    const before = load.mock.calls.length;
    await userEvent.click(within(panel()).getByRole("button", { name: "Actualiser" }));
    await waitFor(() => expect(load.mock.calls.length).toBeGreaterThan(before));

    expect(within(panel()).getByRole("tab", { name: "Fichiers", selected: true })).toBeTruthy();
    await userEvent.click(within(panel()).getByRole("button", { name: "Fermer le panneau" }));
    expect(screen.queryByRole("dialog", { name: "Panneau latéral" })).toBeNull();
  });

  it("moves focus into the files panel and back to the control that opened it", async () => {
    await open();
    const opener = screen.getByRole("button", { name: "Fichiers" });
    const keyboard = userEvent.setup();
    opener.focus();
    await keyboard.keyboard("{Enter}");
    expect(document.activeElement).toBe(within(panel()).getByRole("tab", { name: "Fichiers" }));
    expect(panel().getAttribute("aria-modal")).toBeNull();
    await keyboard.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Panneau latéral" })).toBeNull();
    expect(document.activeElement).toBe(opener);

    await keyboard.keyboard("{Enter}");
    await keyboard.click(within(panel()).getByRole("button", { name: "Fermer le panneau" }));
    expect(document.activeElement).toBe(opener);

    // Not all browsers give a button focus when it is tapped.
    screen.getByRole("textbox", { name: "Message" }).focus();
    fireEvent.click(opener);
    await keyboard.keyboard("{Escape}");
    expect(document.activeElement).toBe(opener);
  });

  it.each(["tab", "draft"])("keeps focus on the %s when a remembered source loads", async (target) => {
    await open();
    const opener = screen.getByRole("button", { name: "Fichiers" });
    const draft = screen.getByRole("textbox", { name: "Message" });
    await userEvent.click(opener);
    await userEvent.click(await within(panel()).findByRole("button", { name: /page\.html/ }));
    const source = await within(panel()).findByRole("textbox", { name: "page.html" });
    expect(document.activeElement).toBe(source);
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(opener);

    // Reopen and choose where to work before the file request resolves.
    fireEvent.click(opener);
    const tab = within(panel()).getByRole("tab", { name: "Fichiers" });
    expect(document.activeElement).toBe(tab);
    if (target === "draft") draft.focus();
    await within(panel()).findByRole("textbox", { name: "page.html" });
    expect(document.activeElement).toBe(target === "draft" ? draft : tab);
  });

  it("keeps keyboard navigation inside the panel while a chosen file loads", async () => {
    await open();
    const opener = screen.getByRole("button", { name: "Fichiers" });
    await userEvent.click(opener);
    const file = await within(panel()).findByRole("button", { name: /page\.html/ });
    file.focus();
    fireEvent.click(file);
    expect(document.activeElement).not.toBe(file);
    expect(panel().contains(document.activeElement)).toBe(true);
    const draft = screen.getByRole("textbox", { name: "Message" });
    draft.focus();
    await within(panel()).findByRole("textbox", { name: "page.html" });
    expect(document.activeElement).toBe(draft);
  });

  it("keeps keyboard focus in the folder after returning from a file, so Escape still closes it", async () => {
    await open();
    const opener = screen.getByRole("button", { name: "Fichiers" });
    const keyboard = userEvent.setup();
    await keyboard.click(opener);
    await keyboard.click(await within(panel()).findByRole("button", { name: /page\.html/ }));
    await within(panel()).findByRole("textbox", { name: "page.html" });

    within(panel()).getByRole("button", { name: "Retour à la liste" }).focus();
    await keyboard.keyboard("{Enter}");
    expect(document.activeElement).toBe(within(panel()).getByRole("heading", { name: "Dossier de travail" }));
    await keyboard.tab();
    expect(document.activeElement).toBe(within(panel()).getByRole("button", { name: "Actualiser" }));
    await keyboard.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Panneau latéral" })).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("does not move the draft focus on returning from a file without focusing the button", async () => {
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await within(panel()).findByRole("button", { name: /page\.html/ }));
    await within(panel()).findByRole("textbox", { name: "page.html" });

    const draft = screen.getByRole("textbox", { name: "Message" });
    draft.focus();
    fireEvent.click(within(panel()).getByRole("button", { name: "Retour à la liste" }));
    expect(within(panel()).getByRole("heading", { name: "Dossier de travail" })).toBeTruthy();
    expect(document.activeElement).toBe(draft);
  });

  it("renders Markdown with the folder's images, and its source", async () => {
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await within(panel()).findByRole("button", { name: /notes/ }));
    await userEvent.click(await within(panel()).findByRole("button", { name: /budget\.md/ }));

    expect(await within(panel()).findByRole("heading", { name: "Résultat" })).toBeTruthy();
    const images = within(panel()).getAllByRole("img");
    expect(images.map((image) => image.getAttribute("src"))).toEqual(["/ws/files/1/raw?path=chart.png"]);
    // An outside image is a link, as in the chat; a path that leaves the folder is its text.
    expect(within(panel()).getByRole("link", { name: "Image : Ailleurs" })).toBeTruthy();
    expect(within(panel()).getByText(/Dehors/)).toBeTruthy();

    await userEvent.click(within(panel()).getByRole("button", { name: "Source" }));
    await waitFor(() => expect(panel().querySelector(".cm-content")?.textContent).toContain("## Résultat"));
    expect(document.activeElement).toBe(within(panel()).getByRole("textbox", { name: "budget.md" }));
    await userEvent.click(within(panel()).getByRole("button", { name: "Aperçu" }));
    // A relative link of the file starts from its directory.
    await userEvent.click(await within(panel()).findByRole("button", { name: "Le code" }));
    await waitFor(() => expect(panel().querySelector(".cm-content")?.textContent).toContain("fn main() {}"));
    expect(within(panel()).getByRole("link", { name: "Télécharger" }).getAttribute("href")).toBe(
      "/ws/files/1/raw?path=notes%2Fmain.rs&download=1",
    );
    await userEvent.click(within(panel()).getByRole("button", { name: "Retour à la liste" }));
    expect(within(panel()).getByRole("button", { name: /budget\.md/ })).toBeTruthy();
  });

  it("shows an image, a table and HTML as source", async () => {
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(await within(panel()).findByRole("button", { name: /chart\.png/ }));
    expect((await within(panel()).findByRole("img", { name: "chart.png" })).getAttribute("src")).toBe(
      "/ws/files/1/raw?path=chart.png",
    );

    await userEvent.click(within(panel()).getByRole("button", { name: "Retour à la liste" }));
    await userEvent.click(within(panel()).getByRole("button", { name: /data\.csv/ }));
    expect(await within(panel()).findByRole("cell", { name: "Courses" })).toBeTruthy();

    await userEvent.click(within(panel()).getByRole("button", { name: "Retour à la liste" }));
    await userEvent.click(within(panel()).getByRole("button", { name: /page\.html/ }));
    await waitFor(() => expect(panel().querySelector(".cm-content")?.textContent).toContain("<script>"));
    expect(panel().querySelector("script")).toBeNull();
  });

  it("opens a file that a message names, and leaves other paths as text", async () => {
    await open(
      assistant(
        1,
        [
          `Voir [le budget](notes/budget.md), \`${ROOT}/notes/main.rs:3\` et [dehors](../token).`,
          "Aussi `/etc/passwd`, `absent.md`, [absent](notes/absent.md) et `cargo build`.",
        ].join("\n\n"),
      ),
      ended(2),
    );

    const budget = await screen.findByRole("button", { name: "le budget" });
    const source = await screen.findByRole("button", { name: `${ROOT}/notes/main.rs:3` });
    for (const text of ["dehors", "absent"]) {
      expect(screen.queryByRole("button", { name: text })).toBeNull();
      expect(screen.queryByRole("link", { name: text })).toBeNull();
    }
    expect(screen.queryByRole("button", { name: "/etc/passwd" })).toBeNull();
    expect(screen.queryByRole("button", { name: "absent.md" })).toBeNull();

    // A quote keeps the paths that show as buttons.
    const range = document.createRange();
    range.selectNodeContents(budget.closest("p")!);
    expect(rangeText(range)).toBe(`Voir le budget, ${ROOT}/notes/main.rs:3 et dehors.`);
    // So does the reply's text around a passage.
    range.setStartAfter(source);
    expect(quotedPassage(budget.closest("[data-quotable]")!, range)).toMatchObject({
      text: "et dehors.",
      prefix: expect.stringContaining("/notes/main.rs:3 "),
    });

    screen.getByRole("textbox", { name: "Message" }).focus();
    fireEvent.click(budget);
    expect(await within(panel()).findByRole("heading", { name: "Résultat" })).toBeTruthy();
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(budget);
  });

  it("links a file that a later turn wrote", async () => {
    await open(assistant(1, "Voici `notes/plus.md`."), ended(2));
    await waitFor(() => expect(load).toHaveBeenCalledWith("/ws/files/1?path=notes"));
    expect(screen.queryByRole("button", { name: "notes/plus.md" })).toBeNull();

    const notes = FOLDERS["notes"]!;
    notes.push(item("plus.md"));
    try {
      await act(async () => FakeSocket.last().receive(assistant(3, "C’est écrit.")));
      await act(async () => FakeSocket.last().receive(ended(4)));
      expect(await screen.findByRole("button", { name: "notes/plus.md" })).toBeTruthy();
    } finally {
      notes.pop();
    }
  });

  it("shows an old report as a line with its title", async () => {
    await open(entry(1, { type: "report", id: "8393baf3b14e48a4a8f291a112a1940b", title: "Budget" }));
    expect(screen.getByText("Document publié : Budget")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Budget/ })).toBeNull();
  });
});

// Switch the automatic preference without closing the live panel or recreating a folder.
function browserLanguage() {
  const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-FR"]);
  return (language: "fr" | "en") => {
    languages.mockReturnValue([language]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
  };
}

describe("working folder language", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it.each([
    { error: false, fr: "Dossier vide.", en: "Empty folder." },
    { error: true, fr: "Impossible de lire le dossier.", en: "Couldn’t read the folder." },
  ])("localizes loading and the result without retrying ($en)", async ({ error, fr, en }) => {
    const choose = browserLanguage();
    let finish!: (response: Response) => void;
    const read = vi.fn((_url: string) => new Promise<Response>(resolve => { finish = resolve; }));
    vi.stubGlobal("fetch", read);
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    const view = within(panel());
    const status = view.getByRole("status");
    expect(status.textContent).toBe("Chargement…");
    const refresh = view.getByRole("button", { name: "Actualiser" });
    refresh.focus();
    choose("en");
    expect(view.getByRole("status")).toBe(status);
    expect(status.textContent).toBe("Loading…");
    expect(view.getByRole("button", { name: "Refresh" })).toBe(document.activeElement);
    await act(async () => finish(error ? new Response(null, { status: 403 }) :
      Response.json({ root: ROOT, entries: [], truncated: false })));
    if (error) expect(view.getByRole("alert").textContent).toBe(en);
    else expect(view.getByText(en)).toBeTruthy();
    choose("fr");
    if (error) expect(view.getByRole("alert").textContent).toBe(fr);
    else expect(view.getByText(fr)).toBeTruthy();
    expect(document.activeElement).toBe(refresh);
    expect(read.mock.calls).toEqual([["/ws/files/1?path="]]);
  });

  it("translates cached row metadata but preserves the user's names, message and keyboard focus", async () => {
    const choose = browserLanguage();
    const file = { ...item("Dossier vide.txt"), size: 1536 };
    const folder = "Mon été";
    const read = vi.fn(async (url: string) => {
      const root = url === "/ws/files/1?path=";
      const entries = root ? [item(folder, "folder"), item("Raccourci", "link"), item("Entrée", "other")] : [file];
      return Response.json({ root: ROOT, entries, truncated: root });
    });
    vi.stubGlobal("fetch", read);
    const message = "Laisse mon texte et le nom du fichier en français.";
    await open(entry(1, { type: "user", text: message }));
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    const view = within(panel());
    const toggle = await view.findByRole("button", { name: folder });
    toggle.focus();
    await userEvent.keyboard("{Enter}");
    const row = await view.findByRole("button", { name: /^Dossier vide\.txt/ });
    const date = row.querySelector("time")!;
    const expectedPaths = ["/ws/files/1?path=", "/ws/files/1?path=" + encodeURIComponent(folder)];
    const socket = FakeSocket.last();
    const sent = [...socket.sent];
    for (const [locale, size, link, special, incomplete] of [
      ["fr", "1,5 Ko", "lien", "fichier spécial", "La liste est incomplète."],
      ["en", "1.5 KiB", "link", "special file", "The list is incomplete."],
      ["fr", "1,5 Ko", "lien", "fichier spécial", "La liste est incomplète."],
    ] as const) {
      choose(locale);
      expect(view.getByRole("button", { name: folder })).toBe(toggle);
      expect(toggle.getAttribute("aria-expanded")).toBe("true");
      expect(document.activeElement).toBe(toggle);
      expect(view.getByRole("button", { name: /^Dossier vide\.txt/ })).toBe(row);
      expect(within(row).getByText(size)).toBeTruthy();
      expect(date.getAttribute("datetime")).toBe(file.modified);
      expect(date.textContent).toBe(new Intl.DateTimeFormat(locale, { dateStyle: "short", timeStyle: "short" })
        .format(new Date(file.modified!)));
      for (const text of [file.name, "Raccourci", "Entrée", link, special, incomplete]) {
        expect(view.getByText(text)).toBeTruthy();
      }
      expect(screen.getByText(message)).toBeTruthy();
    }
    expect(read.mock.calls.map(([url]) => url)).toEqual(expectedPaths);
    expect(FakeSocket.all).toEqual([socket]);
    expect(socket.sent).toEqual(sent);
  });
});
