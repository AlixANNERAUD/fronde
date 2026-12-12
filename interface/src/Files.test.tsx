// Files sent with a message, over a socket and uploads the test plays the server on.

import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg } from "./protocol/generated";
import { entry, hello, summary } from "./test-messages";
import { FakeSocket } from "./test-socket";
import { FakeUpload } from "./test-upload";

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

/** Opens the chat with its socket open and the server's hello. */
async function open(limit?: number) {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive({ ...(hello(1, "main", 0) as ServerMsg & { type: "hello" }), attachment_size: limit });
}

const sent = () => FakeSocket.last().sent;
const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const sendButton = () => screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement;
const chips = () => screen.queryByRole("list", { name: "Fichiers à envoyer" });
const png = (name = "image.png") => new File(["\x89PNG"], name, { type: "image/png" });
const text = (name: string, content = "x") => new File([content], name, { type: "text/plain" });

function paste(files: File[], data: Record<string, string> = {}) {
  return fireEvent.paste(box(), { clipboardData: { files, getData: (type: string) => data[type] ?? "" } });
}

async function keep(index: number, id: string, media_type?: string) {
  await act(async () => {
    FakeUpload.all[index]!.keep(id, media_type);
  });
}

describe("files in a message", () => {
  beforeEach(() => {
    FakeSocket.install();
    FakeUpload.install();
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("keeps a new paired conversation, pasted and dropped files on the displayed machine", async () => {
    document.cookie = "fronde_peer_name=portable; Path=/";
    try {
      history.pushState(null, "", "/new?from=machines");
      render(<App />);
      await act(async () => FakeSocket.last().open());
      expect(screen.getByText(/Tu es sur portable/)).toBeTruthy();
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(FakeUpload.all).toHaveLength(0);
      await receive(hello(1, "main", 0));
      expect(box().value).toBe("");
      expect(chips()).toBeNull();
      paste([png()]);
      fireEvent.drop(box(), { dataTransfer: { types: ["Files"], files: [text("a.txt")] } });
      expect(FakeUpload.all.map((upload) => upload.url)).toEqual([
        "/ws/attachments?name=image.png", "/ws/attachments?name=a.txt",
      ]);
      await keep(0, "a1", "image/png");
      await keep(1, "a2");
      await userEvent.click(sendButton());
      const create = sent().at(-1);
      if (create?.type !== "create") throw new Error("no create");
      expect(create.attachments).toEqual(["a1", "a2"]);
      await receive({ type: "created", client_id: create.client_id, thread: 7 });
      expect(location.pathname).toBe("/t/7");
      expect(location.search).toBe("");
      expect(FakeSocket.all).toHaveLength(1);
      expect(new URL(FakeSocket.last().url).host).toBe(location.host);
      expect(screen.getByText(/Tu es sur portable/)).toBeTruthy();
    } finally {
      document.cookie = "fronde_peer_name=; Path=/; Max-Age=0";
    }
  });

  it("uploads a pasted image, waits for it, then sends it with the message", async () => {
    await open();
    expect(paste([png()])).toBe(false);
    expect(FakeUpload.all[0]!.url).toBe("/ws/attachments?name=image.png");
    expect(within(chips()!).getByText("image.png")).toBeTruthy();
    await act(async () => FakeUpload.all[0]!.progress(1, 4));
    expect((screen.getByRole("progressbar", { name: "Envoi de image.png" }) as HTMLProgressElement).value).toBe(0.25);
    await userEvent.type(box(), "Regarde{Enter}");
    expect(sendButton().disabled).toBe(true);
    expect(sent().some((message) => message.type === "send")).toBe(false);
    await keep(0, "a1", "image/png");
    expect(sendButton().disabled).toBe(false);
    await userEvent.click(sendButton());
    expect(sent().at(-1)).toEqual({ type: "send", text: "Regarde", thread: 1, attachments: ["a1"] });
    expect(box().value).toBe("");
    expect(chips()).toBeNull();
  });

  it("leaves a text paste alone, even with a picture of it", async () => {
    await open();
    expect(paste([], { "text/plain": "salut" })).toBe(true);
    expect(paste([png()], { "text/plain": "1 2", "text/html": "<table></table>" })).toBe(true);
    expect(FakeUpload.all).toHaveLength(0);
    expect(paste([text("a.txt")], { "text/plain": "/home/user/a.txt" })).toBe(false);
    expect(FakeUpload.all).toHaveLength(1);
  });

  it("takes dropped files and files from the dialog, and sends files alone", async () => {
    await open();
    fireEvent.drop(box(), { dataTransfer: { types: ["Files"], files: [text("a.txt")] } });
    await userEvent.upload(screen.getByTestId("files"), [text("b.txt")]);
    expect(FakeUpload.all.map((upload) => upload.body!.name)).toEqual(["a.txt", "b.txt"]);
    expect(screen.getByRole("button", { name: "Joindre des fichiers" })).toBeTruthy();
    await keep(1, "b2");
    await keep(0, "a1");
    await userEvent.click(sendButton());
    // In the order added, whatever order the uploads ended in.
    expect(sent().at(-1)).toEqual({ type: "send", text: "", thread: 1, attachments: ["a1", "b2"] });
  });

  it("removes a file, stopping its upload", async () => {
    await open();
    paste([text("a.txt"), text("b.txt")]);
    await userEvent.click(screen.getByRole("button", { name: "Retirer a.txt" }));
    expect(FakeUpload.all[0]!.aborted).toBe(true);
    expect(within(chips()!).queryByText("a.txt")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Retirer b.txt" }));
    expect(chips()).toBeNull();
    expect(sendButton().disabled).toBe(true);
  });

  it("switches attachment labels in place and removes only the named file by keyboard", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    const name = 'note <em> & "été".txt';
    paste([text(name), text("keep.txt", "x".repeat(1536))]);
    await keep(1, "kept");
    const remove = screen.getByRole("button", { name: `Retirer ${name}` });
    remove.focus();

    languages.mockReturnValue(["en-GB"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    const draft = within(screen.getByRole("list", { name: "Files to send" }));
    expect(draft.getByText(name)).toBeTruthy();
    expect(draft.getByRole("progressbar", { name: `Uploading ${name}` })).toBeTruthy();
    expect(draft.getByText("1.5 KiB")).toBeTruthy();
    expect(draft.getByRole("button", { name: `Remove ${name}` })).toBe(remove);
    expect(document.activeElement).toBe(remove);
    await userEvent.keyboard("{Enter}");
    expect(FakeUpload.all[0]!.aborted).toBe(true);
    expect(draft.queryByText(name)).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(sent().at(-1)).toMatchObject({ type: "send", attachments: ["kept"] });
  });

  it("labels received attachments and their sizes in English", async () => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    await open();
    await receive(
      entry(1, {
        type: "user",
        text: "",
        attachments: [
          { id: "a1", name: "report.pdf", media_type: "application/pdf", size: 2_500_000 },
          { id: "a2", name: "note.txt", media_type: "text/plain", size: 12 },
        ],
      }),
    );
    const files = within(screen.getByRole("list", { name: "Attachments" }));
    expect(files.getByRole("link", { name: "report.pdf 2.4 MiB" }).getAttribute("download")).toBe("report.pdf");
    expect(files.getByRole("link", { name: "note.txt 12 B" })).toBeTruthy();
  });

  it("deletes a removed upload and keeps files that were sent", async () => {
    await open();
    const request = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", request);
    paste([text("remove.txt"), text("send.txt")]);
    await keep(0, "removed");
    await keep(1, "sent");
    await userEvent.click(screen.getByRole("button", { name: "Retirer remove.txt" }));
    await userEvent.click(sendButton());
    expect(request).toHaveBeenCalledExactlyOnceWith("/ws/attachments/removed", { method: "DELETE" });
    expect(sent().at(-1)).toMatchObject({ type: "send", attachments: ["sent"] });
  });

  it("says in French what was too large, too many or failed", async () => {
    await open(1024);
    paste([text("big.log", "x".repeat(1025))]);
    expect(screen.getByRole("alert").textContent).toBe("« big.log » dépasse 1 Ko.");
    expect(FakeUpload.all).toHaveLength(0);
    paste(Array.from({ length: 11 }, (_, n) => text(`${n}.txt`)));
    expect(screen.getByRole("alert").textContent).toBe("10 fichiers au plus par message.");
    expect(FakeUpload.all).toHaveLength(10);
    await act(async () => {
      FakeUpload.all[0]!.refuse(500);
      FakeUpload.all[1]!.refuse(413);
      FakeUpload.all[2]!.responseText = "Envoie les fichiers déjà ajoutés ou attends leur expiration.";
      FakeUpload.all[2]!.responseTypeHeader = "text/plain; charset=utf-8";
      FakeUpload.all[2]!.refuse(429);
      FakeUpload.all[3]!.responseText = "<html>Rate limited</html>";
      FakeUpload.all[3]!.responseTypeHeader = "text/html";
      FakeUpload.all[3]!.refuse(429);
    });
    expect(screen.getByText(/L’envoi de « 0.txt » a échoué/)).toBeTruthy();
    expect(screen.getByText("« 1.txt » est trop volumineux.")).toBeTruthy();
    expect(screen.getByText("Envoie les fichiers déjà ajoutés ou attends leur expiration.")).toBeTruthy();
    expect(screen.getByText("Trop de fichiers à envoyer. Réessaie plus tard.")).toBeTruthy();
    expect(screen.queryByText(/Rate limited/)).toBeNull();
    for (let index = 4; index < 10; index += 1) await keep(index, `f${index}`);
    expect(sendButton().disabled).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Retirer 0.txt" }));
    await userEvent.click(screen.getByRole("button", { name: "Retirer 1.txt" }));
    await userEvent.click(screen.getByRole("button", { name: "Retirer 2.txt" }));
    await userEvent.click(screen.getByRole("button", { name: "Retirer 3.txt" }));
    expect(sendButton().disabled).toBe(false);
  });

  it("makes a new thread with its files", async () => {
    await open();
    await act(async () => {
      history.pushState(null, "", "/new");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    paste([text("devis.txt")]);
    await keep(0, "a1");
    await userEvent.click(sendButton());
    expect(sent().at(-1)).toMatchObject({ type: "create", text: "", attachments: ["a1"] });
    expect(screen.getByRole("link", { name: /devis.txt/ })).toBeTruthy();
  });

  it("keeps a refused new thread’s text, files and model until a retry is accepted", async () => {
    await open();
    const goToNew = () => act(async () => {
      history.pushState(null, "", "/new");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    const providers = [
      { id: "claude", name: "Claude", models: [] },
      { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }] },
    ];
    await receive({ type: "threads", threads: [summary(1, "Fronde")], providers });
    await goToNew();
    const fetch = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", fetch);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "Codex");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "Sol");
    await userEvent.type(box(), "Mon brouillon");
    paste([text("devis.txt")]);
    await keep(0, "a1");
    await userEvent.click(sendButton());
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect(create).toMatchObject({ text: "Mon brouillon", provider: "codex", model: "sol", attachments: ["a1"] });
    expect(screen.queryByRole("button", { name: "Retirer devis.txt" })).toBeNull();

    await receive({ type: "thread_refused", client_id: create.client_id, reason: "Réessaie plus tard." });
    expect(location.pathname).toBe("/new");
    expect(screen.getByRole("alert").textContent).toContain("Réessaie plus tard.");
    expect(box().value).toBe("Mon brouillon");
    expect(within(chips()!).getByText("devis.txt")).toBeTruthy();
    expect((screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement).value).toBe("sol");

    await userEvent.type(box(), " corrigé");
    await userEvent.click(sendButton());
    const retry = sent().at(-1);
    if (retry?.type !== "create") throw new Error("no retry");
    expect(retry).toMatchObject({ text: "Mon brouillon corrigé", provider: "codex", model: "sol", attachments: ["a1"] });
    expect(retry.client_id).not.toBe(create.client_id);
    await receive(
      { type: "created", client_id: create.client_id, thread: 8 },
      { type: "thread_refused", client_id: create.client_id, reason: "Ancien refus" },
    );
    expect(location.pathname).toBe("/new");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Création de la conversation…")).toBeTruthy();
    await receive({ type: "created", client_id: retry.client_id, thread: 9 }, hello(9, "neuf", 1));
    expect(location.pathname).toBe("/t/9");
    await receive({ type: "thread_refused", client_id: retry.client_id, reason: "Réponse tardive" });
    expect(screen.queryByRole("alert")).toBeNull();
    await goToNew();
    expect(box().value).toBe("");
    expect(chips()).toBeNull();
    expect((screen.getByRole("combobox", { name: "Fournisseur" }) as HTMLSelectElement).value).toBe("claude");
    expect(fetch).not.toHaveBeenCalled();
  });

  it("shows a message's images as pictures and its other files as downloads", async () => {
    await open();
    await receive(
      entry(1, {
        type: "user",
        text: "",
        attachments: [
          { id: "a1", name: "plan.png", media_type: "image/png", size: 10 },
          { id: "b2", name: "devis.pdf", media_type: "application/pdf", size: 2_500_000 },
        ],
      }),
    );
    const files = screen.getByRole("list", { name: "Pièces jointes" });
    expect((within(files).getByRole("img", { name: "plan.png" }) as HTMLImageElement).getAttribute("src")).toBe(
      "/ws/attachments/a1",
    );
    const link = within(files).getByRole("link", { name: /devis.pdf/ });
    expect(link.getAttribute("href")).toBe("/ws/attachments/b2");
    expect(link.getAttribute("download")).toBe("devis.pdf");
    expect(link.textContent).toContain("2,4 Mo");
  });
});
