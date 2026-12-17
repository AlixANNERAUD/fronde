// Files sent with a message, over a socket and uploads the test plays the server on.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
async function open(limit?: number, receipts = false) {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive({
    type: "hello", thread: 1, log_id: "main", last_seq: 0, attachment_size: limit, send_receipts: receipts,
  });
}

const sent = () => FakeSocket.last().sent;
const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const sendButton = () => screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement;
const chips = () => screen.queryByRole("list", { name: "Fichiers à envoyer" });
const png = (name = "image.png") => new File(["\x89PNG"], name, { type: "image/png" });
const text = (name: string, content = "x") => new File([content], name, { type: "text/plain" });
const inProgress = "Trop de téléversements en cours. Attends que l’un se termine, puis réessaie.";
const pendingLimit = "Trop de fichiers en attente. Envoie ou retire les fichiers déjà ajoutés. Ceux d’une page rechargée comptent jusqu’à leur expiration, au plus 24 heures.";

function paste(files: File[], data: Record<string, string> = {}) {
  return fireEvent.paste(box(), { clipboardData: { files, getData: (type: string) => data[type] ?? "" } });
}

function reply(index: number, status: number, body: string, type = "text/plain") {
  const upload = FakeUpload.all[index]!;
  upload.responseText = body;
  upload.responseTypeHeader = type;
  upload.refuse(status);
}

async function keep(index: number, id: string, media_type?: string) {
  await act(async () => {
    FakeUpload.all[index]!.keep(id, media_type);
  });
}

function trackPreviews() {
  const revoke = vi.fn();
  vi.stubGlobal("URL", class extends URL {
    static createObjectURL = (file: Blob) => `blob:${(file as File).name}`;
    static revokeObjectURL = revoke;
  });
  return revoke;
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

  it("keeps the paperclip and file input disabled until the first server hello", async () => {
    history.pushState(null, "", "/");
    render(<App />);
    const attach = screen.getByRole("button", { name: "Joindre des fichiers" }) as HTMLButtonElement;
    const input = screen.getByTestId("files") as HTMLInputElement;
    expect(attach.disabled).toBe(true);
    expect(input.disabled).toBe(true);
    act(() => FakeSocket.last().open());
    expect(attach.disabled).toBe(true);
    expect(input.disabled).toBe(true);
    // Both simple mode and the upload limit are optional on the wire.
    await receive(hello(1, "main", 0));
    expect(attach.disabled).toBe(false);
    expect(input.disabled).toBe(false);
    await userEvent.upload(input, text("note.txt"));
    expect(FakeUpload.all.map(upload => upload.body?.name)).toEqual(["note.txt"]);
  });

  it("never queues a cold file selection, paste or drop, but keeps ordinary text", async () => {
    const person = userEvent.setup();
    history.pushState(null, "", "/");
    render(<App />);
    act(() => FakeSocket.last().open());
    await person.click(box());
    await person.paste("My draft");
    await person.keyboard("{Enter}");
    expect(paste([png()], { "text/plain": "Keep this text" })).toBe(true);
    expect(paste([png()])).toBe(false);
    const drop = { dataTransfer: { types: ["Files"], files: [text("drop.txt")] } };
    expect(fireEvent.dragOver(box(), drop)).toBe(false);
    expect(fireEvent.drop(box(), drop)).toBe(false);
    expect(fireEvent.drop(box(), { dataTransfer: { types: ["text/plain"] } })).toBe(true);
    fireEvent.change(screen.getByTestId("files"), { target: { files: [text("pick.txt")] } });
    expect(FakeUpload.all.map(upload => upload.body?.name)).toEqual([]);
    expect(chips()).toBeNull();
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: true });
    expect(box().value).toBe("My draft");
    expect(chips()).toBeNull();
    expect(FakeUpload.all).toHaveLength(0);
    expect(sent()).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    expect(paste([png()])).toBe(false);
    expect(FakeUpload.all.map(upload => upload.body?.name)).toEqual(["image.png"]);
  });

  it("keeps uploads and the last size limit while the same node reconnects, without sending", async () => {
    await open(1, true);
    fireEvent.change(box(), { target: { value: "  My draft  " } });
    paste([text("first.txt")]);
    await keep(0, "a1");
    const first = FakeSocket.last();
    act(() => first.drop(1006));
    expect(sendButton().disabled).toBe(true);
    await userEvent.upload(screen.getByTestId("files"), [text("next.txt"), text("big.txt", "xx")]);
    expect(FakeUpload.all.map(upload => upload.body?.name)).toEqual(["first.txt", "next.txt"]);
    await keep(1, "a2");
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    act(() => document.dispatchEvent(new Event("visibilitychange")));
    expect(FakeSocket.last()).not.toBe(first);
    act(() => FakeSocket.last().open());
    expect(sendButton().disabled).toBe(true);
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true });
    expect(box().value).toBe("  My draft  ");
    expect(FakeUpload.all).toHaveLength(2);
    expect(sent().map(message => message.type)).toEqual(["hello"]);
    await userEvent.click(sendButton());
    expect(sent().at(-1)).toMatchObject({ type: "send_with_receipt", text: "My draft", attachments: ["a1", "a2"] });
  });

  it.each([
    ["fr", "Essayer avec un fichier", /dès la sélection/, "Retirer note.txt"],
    ["en", "Try with a file", /as soon as you select/, "Remove note.txt"],
  ] as const)("shows first-task file help without picking, uploading or sending a draft (%s)", async (
    language, title, warning, remove,
  ) => {
    vi.stubGlobal("fetch", vi.fn());
    vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
    const person = userEvent.setup();
    const copy = vi.spyOn(navigator.clipboard, "writeText");
    await open();
    await receive({ type: "threads", threads: [summary(1, "Fronde")] });
    const picker = screen.getByTestId("files");
    const pick = vi.spyOn(picker, "click");
    await person.type(box(), "My draft");
    const toggle = screen.getByText(title);
    const help = toggle.closest("details")!;
    expect(help.open).toBe(false);
    await person.click(toggle);
    expect(help.open).toBe(true);
    expect(within(help).getByText(warning)).toBeTruthy();
    expect(pick).not.toHaveBeenCalled();
    expect(copy).not.toHaveBeenCalled();
    expect(FakeUpload.all).toHaveLength(0);
    expect(box().value).toBe("My draft");
    await person.upload(picker, text("note.txt"));
    expect(FakeUpload.all).toHaveLength(1);
    await act(async () => FakeUpload.all[0]!.refuse(500));
    await person.click(screen.getByRole("button", { name: remove }));
    expect(screen.getByText(title).closest("details")?.open).toBe(true);
    expect(FakeUpload.all).toHaveLength(1);
    expect(fetch).not.toHaveBeenCalled();
    expect(box().value).toBe("My draft");
    expect(sent()).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("anchors the file instructions on toggle, not on updates to the empty conversation", async () => {
    const person = userEvent.setup();
    await open();
    const list: ServerMsg = { type: "threads", threads: [summary(1, "Fronde")] };
    await receive(list);
    const toggle = screen.getByText("Essayer avec un fichier");
    const scroll = vi.fn();
    toggle.scrollIntoView = scroll;
    await person.click(toggle);
    await waitFor(() => expect(scroll).toHaveBeenLastCalledWith(expect.objectContaining({ block: "start" })));
    await receive(list);
    expect(scroll).toHaveBeenCalledOnce();
    await person.click(toggle);
    await waitFor(() => expect(scroll).toHaveBeenLastCalledWith(expect.objectContaining({ block: "nearest" })));
    expect(document.activeElement).toBe(toggle);
    expect(FakeUpload.all).toHaveLength(0);
    expect(sent()).toHaveLength(1);
  });

  it.each([
    ["fr", "Essayer avec un fichier"],
    ["en", "Try with a file"],
  ])("keeps only the focused, open file guide in view on mobile resize (%s)", async (language, title) => {
    let mobile = false;
    let resize = () => {};
    vi.spyOn(navigator, "languages", "get").mockReturnValue([language]);
    vi.stubGlobal("matchMedia", (query: string) => new class extends EventTarget {
      get matches() { return mobile && query === "(width < 48rem)"; }
    });
    vi.stubGlobal("ResizeObserver", class {
      constructor(private readonly callback: () => void) {}
      observe(viewport: Element) {
        if (viewport.hasAttribute("data-quote-view")) resize = this.callback;
      }
      disconnect() {}
    });
    const person = userEvent.setup();
    await open();
    await receive({ type: "threads", threads: [summary(1, "Fronde")] });
    const pick = vi.spyOn(screen.getByTestId("files"), "click");
    await person.type(box(), "My draft");
    const toggle = screen.getByText(title);
    const scroll = vi.fn();
    toggle.scrollIntoView = scroll;
    await person.click(toggle);
    await waitFor(() => expect(scroll).toHaveBeenCalledWith(expect.objectContaining({ block: "start" })));
    scroll.mockClear();
    resize();
    expect(scroll).not.toHaveBeenCalled();
    mobile = true;
    resize();
    resize();
    const nearest = { block: "nearest", inline: "nearest" };
    expect(scroll.mock.calls).toEqual([[nearest], [nearest]]);
    expect(document.activeElement).toBe(toggle);

    scroll.mockClear();
    const copy = within(toggle.closest("section")!).getByRole("button");
    copy.scrollIntoView = vi.fn();
    copy.focus();
    resize();
    expect(copy.scrollIntoView).not.toHaveBeenCalled();
    expect(scroll).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(copy);

    await person.click(toggle);
    await waitFor(() => expect(scroll).toHaveBeenCalledOnce());
    expect(toggle.closest("details")!.open).toBe(false);
    expect(document.activeElement).toBe(toggle);
    scroll.mockClear();
    resize();
    expect(scroll).not.toHaveBeenCalled();
    expect(pick).not.toHaveBeenCalled();
    expect(FakeUpload.all).toHaveLength(0);
    expect(box().value).toBe("My draft");
    expect(sent()).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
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

  it("waits for the upload and then for the node to record the message and file", async () => {
    await open(undefined, true);
    expect(paste([png()])).toBe(false);
    expect(FakeUpload.all[0]!.url).toBe("/ws/attachments?name=image.png");
    expect(within(chips()!).getByText("image.png")).toBeTruthy();
    await act(async () => FakeUpload.all[0]!.progress(1, 4));
    expect((screen.getByRole("progressbar", { name: "Envoi de image.png" }) as HTMLProgressElement).value).toBe(0.25);
    await userEvent.type(box(), "Regarde{Enter}");
    expect(sendButton().disabled).toBe(true);
    expect(sent()).toHaveLength(1);
    await keep(0, "a1", "image/png");
    expect(sendButton().disabled).toBe(false);
    await userEvent.click(sendButton());
    const first = sent().at(-1);
    expect(first).toEqual({
      type: "send_with_receipt", client_id: expect.any(String), log_id: "main", last_seq: 0,
      text: "Regarde", thread: 1, attachments: ["a1"],
    });
    if (first?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(screen.getByText("Envoi du message…")).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    await receive({ type: "sent", client_id: first.client_id, thread: 1, log_id: "main", seq: 1 });
    expect(box().value).toBe("");
    expect(chips()).toBeNull();
    expect(screen.getByText(/Message enregistré par Fronde/)).toBeTruthy();
    await userEvent.type(box(), "Ensuite{Enter}");
    expect(sent()).toHaveLength(2);
    await receive(entry(1, { type: "user", text: "Regarde" }));
    expect(screen.queryByText(/Message enregistré par Fronde/)).toBeNull();
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(box().value).toBe("Ensuite");
  });

  it("keeps the exact draft and uploaded file through refusal and a lost receipt, without reuploading", async () => {
    await open(undefined, true);
    const request = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", request);
    const draft = "  Un brouillon\nà vérifier  ";
    fireEvent.change(box(), { target: { value: draft } });
    paste([text("devis.txt")]);
    await keep(0, "a1");
    await userEvent.click(sendButton());
    const first = sent().at(-1);
    if (first?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(first.text).toBe(draft.trim());
    await receive({ type: "thread_refused", thread: 1, client_id: first.client_id, reason: "Occupé." });
    expect(screen.getByRole("alert").textContent).toBe("Occupé.");
    expect(box().value).toBe(draft);
    expect(within(chips()!).getByText("devis.txt")).toBeTruthy();
    await userEvent.click(sendButton());
    const retry = sent().at(-1);
    if (retry?.type !== "send_with_receipt") throw new Error("no retry");
    expect(retry).toEqual({ ...first, client_id: expect.any(String) });
    expect(retry.client_id).not.toBe(first.client_id);
    await receive({ type: "sent", thread: 1, log_id: "main", client_id: first.client_id, seq: 1 });
    expect(screen.getByText("Envoi du message…")).toBeTruthy();
    act(() => FakeSocket.last().drop(1006));
    expect(box().value).toBe(draft);
    expect(within(chips()!).getByText("devis.txt")).toBeTruthy();
    expect(screen.getByText(/Envoi non confirmé/)).toBeTruthy();
    expect(sendButton().disabled).toBe(true);
    expect(FakeUpload.all).toHaveLength(1);
    expect(request).not.toHaveBeenCalled();
  });

  it.each([4, 999])("keeps the draft and file when the plain receipt skips from 2 to %i", async (seq) => {
    await open(undefined, true);
    await receive(entry(1, { type: "user", text: "Bonjour" }), entry(2, { type: "turn_ended", outcome: "done" }));
    const draft = "  Un autre\nmessage  ";
    fireEvent.change(box(), { target: { value: draft } });
    paste([text("devis.txt")]);
    await keep(0, "a1");
    const old = FakeSocket.last();
    await userEvent.click(sendButton());
    const first = old.sent.at(-1);
    if (first?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(first.last_seq).toBe(2);
    const receipt = { type: "sent", thread: 1, log_id: "main", client_id: first.client_id, seq } as const;
    await receive(receipt);
    const next = FakeSocket.last();
    expect(next).not.toBe(old);
    act(() => {
      old.receive({ ...receipt, seq: 3 });
      next.open();
    });
    await receive(
      { type: "hello", thread: 1, log_id: "main", last_seq: 4, send_receipts: true },
      entry(3, { type: "user", text: first.text }),
      entry(4, { type: "turn_ended", outcome: "done" }),
      { ...receipt, seq: 3 },
    );
    expect(screen.getByText(/Envoi non confirmé/)).toBeTruthy();
    expect(box().value).toBe(draft);
    expect(within(chips()!).getByText("devis.txt")).toBeTruthy();
    expect(sendButton().disabled).toBe(true);
    expect(FakeUpload.all).toHaveLength(1);
    expect(next.sent).toEqual([{ type: "hello", thread: 1, log_id: "main", last_seq: 2 }]);
  });

  it("keeps a legacy send unconfirmed until the owner checks the chat, even after identical text replays", async () => {
    await open();
    await userEvent.type(box(), "Original{Enter}");
    expect(sent().at(-1)).toEqual({ type: "send", text: "Original", thread: 1 });
    await receive(entry(1, { type: "user", text: "Original" }), entry(2, { type: "turn_ended", outcome: "done" }));
    expect(screen.getByText(/Envoi non confirmé/)).toBeTruthy();
    expect(box().value).toBe("Original");
    expect(sendButton().disabled).toBe(true);
    await userEvent.type(box(), "{Enter}");
    const checked = screen.getByRole("button", { name: "J’ai vérifié" });
    const socket = FakeSocket.last();
    act(() => {
      socket.receive(entry(3, { type: "notice", text: "Mise à jour." }));
      fireEvent.click(checked); // This version of the conversation has not been drawn.
    });
    expect(sendButton().disabled).toBe(true);
    await screen.findByText("Mise à jour.");
    await userEvent.click(screen.getByRole("button", { name: "J’ai vérifié" }));
    expect(sent()).toHaveLength(2);
    expect(box().value).toBe("Original");
    expect(sendButton().disabled).toBe(false);
  });

  it("leaves a text paste alone, even with a picture of it", async () => {
    await open();
    expect(paste([], { "text/plain": "salut" })).toBe(true);
    expect(paste([png()], { "text/plain": "1 2", "text/html": "<table></table>" })).toBe(true);
    expect(FakeUpload.all).toHaveLength(0);
    expect(paste([text("a.txt")], { "text/plain": "/home/user/a.txt" })).toBe(false);
    expect(FakeUpload.all).toHaveLength(1);
  });

  it("uses the confirmed type, not the name, preview or reply order, for the draft hint", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    const revoke = trackPreviews();
    await open(undefined, true);
    const jpeg = new File(["binary"], "photo.jpg", { type: "image/jpeg" });
    const heic = new File(["jpeg"], "photo.HEIC", { type: "image/heic" });
    await userEvent.upload(screen.getByTestId("files"), [jpeg, heic]);
    const draft = within(chips()!);
    const [first, second] = draft.getAllByRole("listitem");
    const hint = "Fichier joint, pas une image intégrée";
    expect(first!.querySelector("img")?.getAttribute("src")).toBe("blob:photo.jpg");
    expect(draft.queryByText(hint)).toBeNull();
    await keep(1, "second", "image/jpeg");
    expect(draft.queryByText(hint)).toBeNull();
    expect(revoke).not.toHaveBeenCalled();
    await keep(0, "first", "application/octet-stream");
    expect(within(first!).getByText(hint)).toBeTruthy();
    expect(within(second!).queryByText(hint)).toBeNull();
    expect(first!.querySelector("img")).toBeNull();
    expect(revoke).toHaveBeenCalledExactlyOnceWith("blob:photo.jpg");
    const remove = draft.getByRole("button", { name: "Retirer photo.jpg" });
    remove.focus();
    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(within(first!).getByText("Attached as a file, not an inline image")).toBeTruthy();
    expect(document.activeElement).toBe(remove);
    expect(FakeUpload.all.map(upload => upload.body)).toEqual([jpeg, heic]);
    expect(sent().map(message => message.type)).toEqual(["hello"]);
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    const message = sent().at(-1);
    if (message?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(message.attachments).toEqual(["first", "second"]);
    await receive({ type: "sent", client_id: message.client_id, thread: 1, log_id: "main", seq: 1 });
    expect(screen.queryByText("Attached as a file, not an inline image")).toBeNull();
    expect(revoke).toHaveBeenCalledOnce();
  });

  it("retires only contradicted previews and removes the selected upload once", async () => {
    const revoke = trackPreviews();
    const discard = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", discard);
    await open();
    paste([png("keep.png"), png("document.png"), text("unknown")]);
    await keep(1, "pdf", "application/pdf");
    await keep(0, "image", "image/webp");
    expect(revoke).toHaveBeenCalledExactlyOnceWith("blob:document.png");
    expect(chips()!.querySelector("img")?.getAttribute("src")).toBe("blob:keep.png");
    expect(screen.queryByText("Fichier joint, pas une image intégrée")).toBeNull();
    await keep(2, "binary", "application/octet-stream");
    expect(screen.getByText("Fichier joint, pas une image intégrée")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Retirer document.png" }));
    expect(discard).toHaveBeenCalledExactlyOnceWith("/ws/attachments/pdf", { method: "DELETE" });
    expect(revoke).toHaveBeenCalledOnce();
    expect(sent().map(message => message.type)).toEqual(["hello"]);
    await userEvent.click(screen.getByRole("button", { name: "Retirer keep.png" }));
    expect(revoke.mock.calls).toEqual([["blob:document.png"], ["blob:keep.png"]]);
    await userEvent.click(screen.getByRole("button", { name: "Retirer unknown" }));
    expect(discard.mock.calls.map(([url]) => url)).toEqual([
      "/ws/attachments/pdf", "/ws/attachments/image", "/ws/attachments/binary",
    ]);
    expect(chips()).toBeNull();
    expect(sent()).toHaveLength(1);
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

  it("keeps all staged files reachable by keyboard without sending or answering a request", async () => {
    const person = userEvent.setup();
    const discard = vi.fn().mockResolvedValue({ ok: true });
    vi.stubGlobal("fetch", discard);
    await open();
    await receive({ type: "threads", threads: [summary(1, "Fronde")] });
    await person.type(box(), "My draft");
    paste([text("hot.txt"), text("warm.txt"), text("hot3.txt")]);
    await keep(0, "first");
    await keep(1, "second");
    await keep(2, "third");
    await receive(entry(1, { type: "user", text: "Earlier message" }), entry(2, {
      type: "request",
      id: 7,
      card: { kind: "permission", title: "Check changes", options: [{ id: "yes", kind: "allow_once" }] },
    }));

    const files = chips()!;
    expect(files.classList).toContain("draft-files");
    box().focus();
    for (const name of ["hot3.txt", "warm.txt", "hot.txt"]) {
      await person.tab({ shift: true });
      expect(document.activeElement).toBe(within(files).getByRole("button", { name: `Retirer ${name}` }));
    }
    await person.tab();
    await person.keyboard("{Enter}");
    expect(discard).toHaveBeenCalledExactlyOnceWith("/ws/attachments/second", { method: "DELETE" });
    expect(within(files).getAllByRole("button").map(button => button.getAttribute("aria-label")))
      .toEqual(["Retirer hot.txt", "Retirer hot3.txt"]);
    expect(box().value).toBe("My draft");
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Demandes en attente" })).toBeTruthy();
    expect(sent().map(message => message.type)).toEqual(["hello"]);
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
      reply(2, 429, pendingLimit, "text/plain; charset=utf-8");
      reply(3, 429, "<html>Rate limited</html>", "text/html");
    });
    expect(screen.getByText(/L’envoi de « 0.txt » a échoué/)).toBeTruthy();
    expect(screen.getByText("« 1.txt » est trop volumineux.")).toBeTruthy();
    expect(screen.getByText(pendingLimit)).toBeTruthy();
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

  it("keeps a failed fourth file removable while a decision is open", async () => {
    const person = userEvent.setup();
    const discard = vi.fn();
    vi.stubGlobal("fetch", discard);
    await open();
    await receive({ type: "threads", threads: [summary(1, "Fronde")] });
    await person.type(box(), "Brouillon");
    paste([text("a"), text("b"), text("c")]);
    await keep(0, "first");
    await keep(1, "second");
    await keep(2, "third");
    await receive(entry(1, { type: "user", text: "Question" }), entry(2, {
      type: "request",
      id: 8,
      card: { kind: "permission", title: "Changes?", options: [{ id: "yes", kind: "allow_once" }] },
    }));
    paste([text("failed.txt")]);
    await act(async () => FakeUpload.all[3]!.refuse(413));
    const hint = screen.getByText("Retire les fichiers en échec pour envoyer.");
    expect(hint.classList).toContain("draft-failure-hint");
    expect(within(chips()!).getByRole("alert").textContent).toBe("« failed.txt » est trop volumineux.");
    box().focus();
    await person.tab({ shift: true });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Retirer failed.txt" }));
    await person.keyboard("{Enter}");
    expect(hint.isConnected).toBe(false);
    expect(within(chips()!).getAllByRole("button")).toHaveLength(3);
    expect(box().value).toBe("Brouillon");
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(screen.getByRole("navigation", { name: "Demandes en attente" })).toBeTruthy();
    expect(discard).not.toHaveBeenCalled();
    expect(sent().map(message => message.type)).toEqual(["hello"]);
  });

  it("updates upload failures in place without retrying, discarding or sending", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    const request = vi.fn();
    vi.stubGlobal("fetch", request);
    const name = "été <em> & notes.txt";
    await userEvent.type(box(), "Brouillon");
    paste([text(name), text("b"), text("c"), text("d"), text("e"), text("f")]);
    await act(async () => {
      FakeUpload.all[0]!.refuse(413);
      FakeUpload.all[1]!.refuse(401);
      FakeUpload.all[2]!.refuse(408);
      reply(3, 429, inProgress, "Text/Plain; charset=utf-8");
      reply(4, 429, pendingLimit);
      FakeUpload.all[5]!.onerror?.();
    });
    const failures = () => screen.getAllByRole("alert").map((alert) => alert.textContent);
    expect(failures()).toEqual([
      `« ${name} » est trop volumineux.`,
      "Reconnecte-toi, puis ajoute le fichier de nouveau.",
      "L’envoi a expiré. Retire le fichier puis ajoute-le de nouveau.",
      inProgress,
      pendingLimit,
      "L’envoi de « f » a échoué : retire-le puis ajoute-le de nouveau.",
    ]);
    const remove = screen.getByRole("button", { name: `Retirer ${name}` });
    remove.focus();
    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(failures()).toEqual([
      `“${name}” is too large.`,
      "Sign in, then add the file again.",
      "Upload timed out. Remove the file and add it again.",
      "Too many uploads in progress. Wait for one to finish, then try again.",
      "Too many pending files. Send or remove the files you’ve already added. Files from a reloaded page still count for up to 24 hours.",
      "Couldn’t upload “f”. Remove it and add it again.",
    ]);
    expect(screen.getByRole("list", { name: "Files to send" }).querySelector("em")).toBeNull();
    expect(document.activeElement).toBe(remove);
    expect(box().value).toBe("Brouillon");
    expect((screen.getByRole("button", { name: "Send" }) as HTMLButtonElement).disabled).toBe(true);
    expect(FakeUpload.all).toHaveLength(6);
    expect(request).not.toHaveBeenCalled();
    expect(sent().some((message) => message.type === "send")).toBe(false);
  });

  it("never displays unrecognized error text or interprets a non-plain response as a node hint", async () => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    await open();
    paste([text("a"), text("b"), text("c"), text("d")]);
    await act(async () => {
      reply(0, 429, inProgress + " <strong>proxy details</strong>");
      reply(1, 429, pendingLimit, "text/html");
      reply(2, 502, pendingLimit);
      reply(3, 201, "proxy details");
    });
    expect(screen.getAllByRole("alert").map((alert) => alert.textContent)).toEqual([
      "Too many uploads. Try again later.",
      "Too many uploads. Try again later.",
      "Couldn’t upload “c”. Remove it and add it again.",
      "Couldn’t upload “d”. Remove it and add it again.",
    ]);
    expect(document.body.textContent).not.toContain("proxy details");
  });

  it("localizes skipped file names, byte limits and the count limit without starting extra uploads", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open(1536);
    const name = "été <em> & notes.txt";
    const accepted = Array.from({ length: 10 }, (_, n) => text(`${n}.txt`, "x".repeat(1536)));
    paste([text(name, "x".repeat(1537)), ...accepted, text("extra"), text("big", "y".repeat(2000)), text("extra2")]);
    const notice = screen.getByRole("alert");
    expect(notice.textContent).toBe(`« ${name} » dépasse 1,5 Ko. « big » dépasse 1,5 Ko. 10 fichiers au plus par message.`);
    const remove = screen.getByRole("button", { name: "Retirer 0.txt" });
    remove.focus();

    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(notice.textContent).toBe(`“${name}” exceeds 1.5 KiB. “big” exceeds 1.5 KiB. You can add up to 10 files per message.`);
    expect(notice.querySelector("em")).toBeNull();
    expect(document.activeElement).toBe(remove);
    expect(FakeUpload.all.map((upload) => upload.body?.name)).toEqual(accepted.map((file) => file.name));
    await userEvent.keyboard("{Enter}");
    expect(FakeUpload.all[0]!.aborted).toBe(true);
    expect(screen.queryByRole("alert")).toBeNull();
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

  it("keeps the new chat layout and draft when every provider disappears", async () => {
    await open();
    const threads = [summary(1, "Autre", "10:00", { open_requests: 1 })];
    const providers = [{ id: "agent", name: "Bureau", models: [{ id: "sol", name: "Sol" }] }];
    await receive({ type: "threads", threads, providers });
    expect(box().closest(".chat-new")).toBeNull();
    await act(async () => {
      history.pushState(null, "", "/new");
      dispatchEvent(new PopStateEvent("popstate"));
    });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "sol");
    await userEvent.type(box(), "Brouillon");
    paste([text("a.txt"), text("b.txt"), text("c.txt")]);
    for (let i = 0; i < 3; i++) await keep(i, "file" + i);

    await receive({ type: "threads", threads });
    expect(screen.queryByRole("combobox")).toBeNull();
    const reset = within(screen.getByRole("alert")).getByRole("button", { name: "Réinitialiser" });
    expect(sendButton().disabled).toBe(true);
    await userEvent.type(box(), "{Enter}");
    expect(box().closest(".chat-new")).not.toBeNull();
    await userEvent.click(reset);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(box().closest(".chat-new")).not.toBeNull();
    expect(box().value).toBe("Brouillon");
    expect(FakeUpload.all).toHaveLength(3);
    expect(sent()).toHaveLength(1);
    await userEvent.click(sendButton());
    expect(sent().at(-1)).toEqual({
      type: "create", client_id: expect.any(String), text: "Brouillon", attachments: ["file0", "file1", "file2"],
    });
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
    const fetch = vi.fn(async () => Response.json({ peers: [], links: [], can_open: true }));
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
    // Looking up destinations for the next new chat must not discard the accepted file.
    expect(fetch).toHaveBeenCalledExactlyOnceWith("/auth/machines", expect.anything());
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
