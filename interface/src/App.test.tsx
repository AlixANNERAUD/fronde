// The whole interface over a socket the test plays the server on.

import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg } from "./protocol/generated";
import { entry, hello, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

/** The server sends these, and the page draws them. */
async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

/** Opens the interface at `path`, with its socket open. */
async function open(path = "/") {
  history.pushState(null, "", path);
  render(<App />);
  await act(async () => FakeSocket.last().open());
}

const sent = () => FakeSocket.last().sent;

const SEVERAL: ServerMsg = {
  type: "threads",
  threads: [
    summary(1, "Fronde", "09:00"),
    summary(2, "Garage", "11:00", { status: "running", open_requests: 1 }),
    summary(3, "Mesurer la porte", "10:30", { parent: 2, status: "queued" }),
    summary(4, "Impôts", "10:00", { status: "failed" }),
    summary(5, "Vacances", "08:00", { archived: true, status: "done" }),
  ],
};

describe("the interface", () => {
  beforeEach(() => {
    FakeSocket.install();
    vi.stubGlobal("fetch", async (path: string) => {
      if (path !== "/auth/machines") throw new Error(`Unexpected fetch: ${path}`);
      return Response.json({ peers: [], links: [], can_open: true });
    });
  });
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("asks the password only, under a user name for password managers", () => {
    history.pushState(null, "", "/sign-in?error=1");
    const { container } = render(<App />);
    const form = container.querySelector("form");
    expect(form?.getAttribute("action")).toBe("/auth/sign-in");
    expect(form?.getAttribute("method")).toBe("post");
    expect(screen.getByLabelText("Mot de passe").getAttribute("autocomplete")).toBe("current-password");
    expect(container.querySelector('[autocomplete="username"]')?.hasAttribute("hidden")).toBe(true);
    expect(screen.getByRole("alert").textContent).toBe("Mot de passe incorrect.");
    expect(document.title).toBe("Connexion · Fronde");
    // No socket before signing in.
    expect(FakeSocket.all).toHaveLength(0);
  });

  it("chats on the home thread, streaming the answer", async () => {
    await open();
    expect(sent()).toEqual([{ type: "hello", last_seq: 0, thread: 1 }]);
    await receive(
      { type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true },
      user(1, "Salut", "Vacances"),
      entry(2, { type: "tool", id: "t", title: "Consulte l'agenda", state: "running" }),
      entry(3, { type: "assistant", text: "Rien " }),
      entry(4, { type: "assistant", text: "demain." }),
    );
    const chat = screen.getByRole("list", { name: "Conversation" });
    expect(within(chat).getByText("Écrit par Vacances")).toBeTruthy();
    expect(within(chat).getByText("Consulte l'agenda").closest("p")?.textContent).toBe("Consulte l'agenda… (en cours)");
    expect(within(chat).getByText("Rien demain.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(sent().at(-1)).toEqual({ type: "cancel", thread: 1 });
    await receive(entry(5, { type: "turn_ended", outcome: "done" }));
    const box = screen.getByRole("textbox", { name: "Message" });
    await userEvent.type(box, "Merci{Shift>}{Enter}{/Shift}beaucoup{Enter}");
    const message = sent().at(-1);
    if (message?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(message).toMatchObject({ text: "Merci\nbeaucoup", thread: 1, log_id: "main", last_seq: 5 });
    await receive({ type: "sent", client_id: message.client_id, thread: 1, log_id: "main", seq: 6 });
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("");
  });

  it("only clears the confirmed thread when the owner switched to another draft", async () => {
    await open();
    const main = { type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true } as const;
    await receive(main, SEVERAL);
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box(), "Premier{Enter}");
    const message = sent().at(-1);
    if (message?.type !== "send_with_receipt") throw new Error("no receipt requested");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    await userEvent.click(within(list).getByRole("link", { name: /Impôts/ }));
    await receive({ ...main, thread: 4, log_id: "four" });
    await userEvent.type(box(), "Autre brouillon");
    await receive({ type: "sent", thread: 1, log_id: "main", client_id: message.client_id, seq: 1 });
    expect(box().value).toBe("Autre brouillon");
    expect(document.activeElement).toBe(box());
    await userEvent.click(within(list).getByRole("link", { name: /Fronde/ }));
    await receive({ ...main, last_seq: 2 }, user(1, message.text), entry(2, { type: "turn_ended", outcome: "refused" }));
    expect(box().value).toBe("");
    expect(sent().filter(({ type }) => type !== "hello")).toEqual([message]);
  });

  it("distinguishes connecting and replay on a linked node, and rejects stale composer actions", async () => {
    document.cookie = "fronde_peer_name=portable; Path=/";
    try {
      await open();
      expect(screen.getByText(/Tu es sur portable/)).toBeTruthy();
      expect(screen.getByText("Connexion…")).toBeTruthy();
      const greeting = { type: "hello", thread: 1, log_id: "peer", last_seq: 2, send_receipts: true } as const;
      await receive(greeting, user(1, "Bonjour"));
      expect(screen.getByText("Synchronisation de la conversation…")).toBeTruthy();
      expect((screen.getByRole("button", { name: "Stop" }) as HTMLButtonElement).disabled).toBe(true);
      await receive(entry(2, { type: "turn_ended", outcome: "cancelled" }));
      expect(screen.queryByText("Synchronisation de la conversation…")).toBeNull();
      await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Brouillon");
      const button = screen.getByRole("button", { name: "Envoyer" });
      const socket = FakeSocket.last();
      const replacement = { ...greeting, log_id: "replacement", last_seq: 0 };
      act(() => {
        socket.receive(replacement);
        socket.receive(replacement);
        fireEvent.click(button); // The new hello has not been drawn yet.
      });
      expect(sent().every(({ type }) => type === "hello")).toBe(true);
      await receive({ type: "threads", threads: [summary(1, "Fronde")] });
      expect(screen.getByDisplayValue("Brouillon")).toBeTruthy();
      await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
      expect(sent().at(-1)).toMatchObject({
        type: "send_with_receipt", thread: 1, log_id: "replacement", last_seq: 0, text: "Brouillon",
      });
      expect(FakeSocket.all).toHaveLength(1);
      expect(new URL(socket.url).host).toBe(location.host);
    } finally {
      document.cookie = "fronde_peer_name=; Path=/; Max-Age=0";
    }
  });

  it("lists the threads, sub-agents indented, archived folded", async () => {
    await open("/threads");
    await receive(hello(1, "main", 0), SEVERAL);
    const list = screen.getByRole("navigation", { name: "Conversations" });
    const links = within(list).getAllByRole("link");
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      "/new",
      "/t/2",
      "/t/3",
      "/t/4",
      "/",
      "/t/5",
    ]);
    expect(links[1]?.textContent).toContain("Attend ta réponse");
    expect((links[2]?.previousElementSibling as HTMLElement).style.marginInlineStart).toBe("1.25rem");
    expect(links[2]?.textContent).toContain("sous-agent");
    expect(links[3]?.textContent).toContain("Échec");
    expect(within(list).getByText("Archivées (1)")).toBeTruthy();
    expect(document.title).toBe("(1) Fronde");
  });

  it("opens a thread from the list, and keeps each thread's draft", async () => {
    await open();
    await receive(hello(1, "main", 0), SEVERAL);
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "brouillon");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    await userEvent.click(within(list).getByRole("link", { name: /Impôts/ }));
    expect(location.pathname).toBe("/t/4");
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 4 });
    await receive(hello(4, "quatre", 0));
    expect(screen.queryByRole("navigation", { name: "Demandes en attente" })).toBeNull();
    await receive(SEVERAL);
    expect(screen.getByRole("heading", { name: "Impôts" })).toBeTruthy();
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(box().value).toBe("");
    await userEvent.click(screen.getByRole("link", { name: /Ailleurs|Garage \(1\)/ }));
    expect(location.pathname).toBe("/t/2");
    await act(async () => {
      history.back();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    await act(async () => {
      history.back();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(box().value).toBe("brouillon");
  });

  it("renames and archives a thread from its menu", async () => {
    await open("/t/4");
    await receive(hello(4, "quatre", 0), SEVERAL);
    const header = screen.getByRole("banner");
    await userEvent.click(within(header).getByRole("button", { name: "Actions : Impôts" }));
    await userEvent.click(within(header).getByRole("button", { name: "Renommer" }));
    const title = within(header).getByRole("textbox", { name: "Nouveau titre" });
    await userEvent.clear(title);
    await userEvent.type(title, "{Enter}");
    expect(within(header).getByRole("alert").textContent).toBe("Le titre est vide.");
    await userEvent.type(title, "Taxes{Enter}");
    expect(sent().at(-1)).toEqual({ type: "rename", thread: 4, title: "Taxes" });
    await userEvent.click(within(header).getByRole("button", { name: "Actions : Impôts" }));
    await userEvent.click(within(header).getByRole("button", { name: "Archiver" }));
    expect(sent().at(-1)).toEqual({ type: "archive", thread: 4, archived: true });
  });

  it("makes the main thread impossible to archive, and an archived one read-only", async () => {
    await open("/t/5");
    await receive(hello(5, "cinq", 0), SEVERAL);
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    expect(screen.getByText("Conversation archivée : désarchive-la pour lui écrire.")).toBeTruthy();
    const list = screen.getByRole("navigation", { name: "Conversations" });
    fireEvent.click(within(list).getByRole("button", { name: "Actions : Fronde" }));
    expect(within(list).getByRole("button", { name: "Renommer" })).toBeTruthy();
    expect(within(list).queryByRole("button", { name: "Archiver" })).toBeNull();
  });

  it("makes a thread with its first message, then shows it", async () => {
    await open("/new");
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Range le garage{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect(create.text).toBe("Range le garage");
    expect(screen.getByText("Création de la conversation…")).toBeTruthy();
    await receive({ type: "created", client_id: create.client_id, thread: 9 });
    expect(location.pathname).toBe("/t/9");
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 9 });
  });

  it("waits for the saved turn's replay before allowing Stop or another message", async () => {
    await open("/new");
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Encore{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    await receive({ type: "created", client_id: create.client_id, thread: 9 });
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box(), "Brouillon{Enter}");
    expect(box().value).toBe("Brouillon");
    expect((screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement).disabled).toBe(true);
    await receive(hello(9, "neuf", 2), user(1, "Encore"));
    const stop = screen.getByRole("button", { name: "Stop" }) as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
    await userEvent.click(stop);
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 9 });
    await receive(entry(2, { type: "turn_ended", outcome: "done" }));
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toEqual({ type: "send", text: "Brouillon", thread: 9 });
  });

  it("translates only an omitted model in the list and the conversation header", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    await receive(hello(1, "main", 0), {
      type: "threads",
      providers: [{
        id: "claude",
        name: "Claude",
        models: [{ id: "first", name: "First" }, { id: "literal", name: "modèle par défaut" }],
      }],
      threads: [
        summary(1, "Home"),
        summary(2, "Literal", "11:00", { model: "literal" }),
        summary(3, "Other", "09:00", { provider: "unknown", model: "first" }),
      ],
    });
    const header = within(screen.getByRole("banner"));
    const list = within(screen.getByRole("navigation", { name: "Conversations" }));
    expect(header.getByText("Claude · modèle par défaut")).toBeTruthy();
    expect(list.getAllByText("Claude · modèle par défaut")).toHaveLength(2);
    const draft = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(draft, "Brouillon");
    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(header.getByText("Claude · default model")).toBeTruthy();
    expect(list.getByRole("link", { name: /Home.*Claude · default model/ })).toBeTruthy();
    expect(list.getByRole("link", { name: /Literal.*Claude · modèle par défaut/ })).toBeTruthy();
    expect(list.getByText("unknown · first")).toBeTruthy();
    expect(draft.value).toBe("Brouillon");
    expect(sent()).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
  });

  it("makes a thread on the provider and model picked, and names them in its header", async () => {
    const providers = [
      { id: "claude", name: "Claude", models: [] },
      { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }] },
    ];
    const threads: ServerMsg = { type: "threads", threads: [summary(1, "Fronde")], providers };
    await open("/new");
    await receive(hello(1, "main", 0), threads);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "Codex");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "Sol");
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Range le garage{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect([create.provider, create.model]).toEqual(["codex", "sol"]);
    await receive(
      { type: "created", client_id: create.client_id, thread: 9 },
      hello(9, "neuf", 0),
      { ...threads, threads: [summary(9, "Range le garage", "10:00", { provider: "codex", model: "sol" })] },
    );
    expect(within(screen.getByRole("banner")).getByText("Codex · Sol")).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Fournisseur" })).toBeNull();
  });

  const withModels = {
    type: "threads",
    threads: [summary(1, "Fronde", "10:00", { model: "small", can_choose_model: true })],
    providers: [
      {
        id: "claude",
        name: "Claude",
        models: [{ id: "small", name: "Small" }, { id: "large", name: "Large" }],
      },
    ],
  } satisfies ServerMsg;

  it.each(["/new", "/"])("can pick a model and send from the keyboard on %s", async (path) => {
    const keys = userEvent.setup();
    await open(path);
    await receive(hello(1, "main", 0), withModels);
    screen.getByRole("textbox", { name: "Message" }).focus();
    await keys.keyboard("Brouillon");
    await keys.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Joindre des fichiers" }));
    if (path === "/new") {
      await keys.tab();
      expect(document.activeElement).toBe(screen.getByRole("combobox", { name: "Fournisseur" }));
    }
    await keys.tab();
    const model = screen.getByRole("combobox", { name: "Modèle" });
    expect(document.activeElement).toBe(model);
    // jsdom does not implement arrow-key selection on native selects.
    fireEvent.change(model, { target: { value: "large" } });
    expect(document.activeElement).toBe(model);
    await keys.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent()).toHaveLength(1);
    await keys.keyboard("{Enter}");
    expect(sent().at(-1)).toMatchObject({
      type: path === "/new" ? "create" : "send_on_model",
      provider: "claude",
      model: "large",
      text: "Brouillon",
    });
  });

  it("localizes the new chat picker and both actions when a provider disappears", async () => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-GB"]);
    await open("/new");
    await receive(hello(1, "main", 0), withModels);
    expect(screen.getByPlaceholderText("Write the first message…")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Attach files" })).toBeTruthy();
    expect(screen.getByRole("combobox", { name: "Provider" })).toBeTruthy();
    const model = screen.getByRole("combobox", { name: "Model" });
    expect(within(model).getByRole("option", { selected: true }).textContent).toBe("Default model");
    await userEvent.selectOptions(model, "large");
    await receive({ type: "threads", threads: [], providers: [{ id: "codex", name: "Codex", models: [] }] });
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("Your previous choice is no longer available.");
    expect(alert.textContent).toContain("Codex · Default model");
    expect(within(alert).getByRole("button", {
      name: "Use this selection", description: "Codex · Default model",
    })).toBeTruthy();
    await receive({ type: "threads", threads: [] });
    expect(screen.queryByRole("button", { name: "Use this selection" })).toBeNull();
    expect(screen.getByRole("alert").textContent).not.toContain("Codex");
    expect(screen.getByRole("button", { name: "Reset" })).toBeTruthy();
  });

  it.each(["Fournisseur", "Modèle", "Message"])("keeps a focused new chat picker in view without moving focus from %s", async (label) => {
    await open("/new");
    const other = { id: "local", name: "Local", models: [{ id: "xl", name: "XL" }] };
    await receive(hello(1, "main", 0), { ...withModels, providers: [...withModels.providers, other] });
    const editor = screen.getByRole("textbox", { name: "Message" });
    const model = screen.getByRole("combobox", { name: "Modèle" });
    await userEvent.type(editor, "Brouillon");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "local");
    await userEvent.selectOptions(model, "xl");
    const focused = screen.getByLabelText(label);
    focused.focus();
    // jsdom has no layout. The alert makes this short footer scrollable.
    const footer = model.closest(".chat-footer")!;
    const actions = model.closest(".composer-actions")!;
    Object.defineProperties(footer, { scrollHeight: { value: 440 }, clientHeight: { value: 319 } });
    actions.scrollIntoView = vi.fn();
    let resize = () => {};
    const disconnect = vi.fn();
    vi.stubGlobal("ResizeObserver", class {
      constructor(callback: () => void) { resize = callback; }
      observe(target: Element) { if (target === footer) resize(); }
      disconnect = disconnect;
    });

    await receive(withModels);
    expect(document.activeElement).toBe(focused);
    if (focused !== editor) expect(actions.scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    // A routine refresh must not undo the owner's own scrolling.
    await receive(withModels);
    expect(actions.scrollIntoView).toHaveBeenCalledTimes(focused === editor ? 0 : 1);
    resize();
    expect(actions.scrollIntoView).toHaveBeenCalledTimes(focused === editor ? 0 : 2);
    expect(document.activeElement).toBe(focused);
    expect(screen.getByRole("button", { name: "Envoyer" }).matches(":disabled")).toBe(true);
    await receive({ ...withModels, providers: [...withModels.providers, other] });
    expect(disconnect).toHaveBeenCalledTimes(1);
    expect(sent()).toHaveLength(1);
  });

  it("names the exact replacement beside confirmation, even when the new provider offers the same model id", async () => {
    await open("/new");
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    const box = screen.getByRole("textbox", { name: "Message" });
    await userEvent.type(box, "Brouillon");
    const offer = (id: string, name: string, model: string) => receive({
      type: "threads", threads: [],
      providers: [{ id, name, models: [{ id: "first", name: "Autre" }, { id: "large", name: model }] }],
    });
    const confirm = (description: string) => {
      const alert = screen.getByRole("alert");
      expect(alert.textContent).toContain(description);
      return within(alert).getByRole("button", { name: "Confirmer le choix affiché", description });
    };
    await offer("unnamed", " ", "");
    confirm("unnamed · large");
    await offer("first", "Portable", "Sol");
    const previous = confirm("Portable · Sol");
    const longName = "Modèle " + "x".repeat(120) + " Paris";
    await offer("second", "Bureau", longName);
    const current = confirm("Bureau · " + longName);
    fireEvent.click(previous);
    await userEvent.type(box, "{Enter}");
    expect(sent()).toHaveLength(1);
    await userEvent.click(current);
    expect(sent()).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toMatchObject({ type: "create", provider: "second", model: "large", text: "Brouillon" });
  });

  it.each(["touch", "mouse", "keyboard"])("does not confirm a changed offer on %s release", async (input) => {
    await open("/new");
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    const box = screen.getByRole("textbox", { name: "Message" });
    await userEvent.type(box, "Brouillon");
    const offer = (id: string, name: string, model: string) => receive({
      type: "threads", threads: [], providers: [{ id, name, models: [{ id: "large", name: model }] }],
    });
    const button = (description: string) =>
      screen.getByRole("button", { name: "Confirmer le choix affiché", description });
    await offer("first", "Bureau", "Sol");
    const before = button("Bureau · Sol");
    const keys = userEvent.setup();
    before.focus();
    if (input === "keyboard") await keys.keyboard("[Space>]");
    else fireEvent.pointerDown(before, { pointerType: input, pointerId: 7 });

    // A rename can change what the owner saw without changing either id.
    const provider = input === "touch" ? "second" : "first";
    await offer(provider, "Atelier", "Lune");
    const after = button("Atelier · Lune");
    if (input === "keyboard") await keys.keyboard("[/Space]");
    else {
      // A touch release can land on the newly rendered button, including the click.
      fireEvent.pointerUp(after, { pointerType: input, pointerId: 7 });
      fireEvent.click(after, { detail: 1 });
    }
    await userEvent.type(box, "{Enter}");
    expect(sent()).toHaveLength(1);
    expect(button("Atelier · Lune")).toBe(after);

    if (input === "keyboard") {
      after.focus();
      await keys.keyboard("[Space]");
    } else if (input === "mouse") await userEvent.click(after);
    else fireEvent.click(after, { detail: 0 }); // A fresh assistive activation without pointer events.
    expect(sent()).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toMatchObject({ type: "create", provider, model: "large", text: "Brouillon" });
  });

  it("localizes the current, unavailable and default models without changing the draft", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open();
    await receive(hello(1, "main", 0), withModels);
    const picker = screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement;
    expect(picker.title).toBe("Claude : modèle du prochain message. La réponse en cours ne change pas.");
    await userEvent.selectOptions(picker, "large");
    languages.mockReturnValue(["en-US"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("combobox", { name: "Model" })).toBe(picker);
    expect(screen.getByPlaceholderText("Message Fronde…")).toBeTruthy();
    expect(picker.title).toBe("Claude: model for the next message. The current reply won’t change.");
    expect(picker.getAttribute("aria-description")).toBe(picker.title);
    expect(picker.options[0]?.text).toBe("Small · current");
    expect(picker.value).toBe("large");
    await receive({ ...withModels, providers: [{ id: "claude", name: "Claude", models: [{ id: "alt", name: "Alt" }] }] });
    expect(picker.options[0]?.text).toBe("small (unavailable)");
    await userEvent.click(screen.getByRole("button", { name: "Keep current model" }));
    await receive({ ...withModels, threads: [summary(1, "Fronde", "10:00", { can_choose_model: true })] });
    expect(picker.options[0]?.text).toBe("Default model");
    expect(sent()).toHaveLength(1);
  });

  it("translates a lost receipt at display time but leaves the server's own reason intact", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    await open();
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox"), "large");
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Hello{Enter}");
    const sentModel = sent().at(-1);
    if (sentModel?.type !== "send_on_model") throw new Error("no model send");
    expect(screen.getByRole("status").textContent).toBe("Sending message…");
    await receive({ type: "thread_refused", thread: 1, client_id: sentModel.client_id, reason: "Déjà occupé." });
    expect(screen.getByRole("alert").textContent).toBe("Déjà occupé.");
    await userEvent.click(screen.getByRole("button", { name: "Send" }));
    act(() => FakeSocket.last().drop(1006));
    expect(screen.getByRole("alert").textContent).toBe("Delivery not confirmed. Check the conversation before sending again.");
    expect(screen.getByText("Reconnecting…")).toBeTruthy();
    languages.mockReturnValue(["fr"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("alert").textContent).toBe("Envoi non confirmé : vérifie la conversation avant de renvoyer le message.");
    expect(screen.getByDisplayValue("Hello")).toBeTruthy();
  });

  it("switches the model only on the next send and keeps a refused draft until acknowledgement", async () => {
    await open();
    await receive(hello(1, "main", 0), withModels, user(1, "Salut"));
    const picker = () => screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement;
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(picker().selectedOptions[0]?.text).toBe("Small · actuel");
    expect(screen.queryByRole("combobox", { name: "Fournisseur" })).toBeNull();
    expect(within(screen.getByRole("banner")).queryByText("Claude · Small")).toBeNull();
    await userEvent.selectOptions(picker(), "large");
    await userEvent.type(box(), "Et après ?{Enter}");
    expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
    expect(sent()).toHaveLength(1);
    await receive(entry(2, { type: "turn_ended", outcome: "done" }));
    await userEvent.type(box(), "{Enter}");
    const first = sent().at(-1);
    if (first?.type !== "send_on_model") throw new Error("no model send");
    expect(first).toEqual({
      type: "send_on_model",
      client_id: expect.any(String),
      thread: 1,
      provider: "claude",
      model: "large",
      text: "Et après ?",
    });
    await receive({ type: "thread_refused", thread: 1, client_id: first.client_id, reason: "Déjà occupé." });
    expect(box().value).toBe("Et après ?");
    expect(document.activeElement).toBe(box());
    expect(picker().value).toBe("large");
    await userEvent.type(box(), "{Enter}");
    const retry = sent().at(-1);
    if (retry?.type !== "send_on_model") throw new Error("no retry");
    expect(retry.client_id).not.toBe(first.client_id);
    await receive({ type: "sent_on_model", client_id: retry.client_id, thread: 1, log_id: "main", seq: 3 });
    expect(box().value).toBe("");
  });

  it("never redirects a draft to another model when the catalog changes", async () => {
    await open();
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    await receive({ type: "threads", threads: [summary(1, "Fronde")] });
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Encore{Enter}");
    expect(sent()).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Garder le modèle actuel" }));
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toEqual({ type: "send", text: "Encore", thread: 1 });
  });

  it("does not apply an identically named model on a replacement provider", async () => {
    await open();
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    await receive({
      type: "threads",
      threads: [summary(1, "Fronde", "10:00", { provider: "codex", model: "small", can_choose_model: true })],
      providers: [{ id: "codex", name: "Codex", models: [{ id: "large", name: "Large" }] }],
    });
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Encore{Enter}");
    expect(sent()).toHaveLength(1);
    expect(screen.getByRole("alert").textContent).toContain("plus disponible");
  });

  it("keeps the selected model with its own conversation's draft", async () => {
    await open();
    const rows: ServerMsg = {
      ...withModels,
      threads: [
        summary(1, "Fronde", "10:00", { model: "small", can_choose_model: true }),
        summary(2, "Garage", "10:01", { model: "small", can_choose_model: true }),
      ],
    };
    await receive(hello(1, "main", 0), rows);
    const picker = () => screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement;
    await userEvent.selectOptions(picker(), "large");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    await userEvent.click(within(list).getByRole("link", { name: /Garage/ }));
    await receive(hello(2, "garage", 0));
    expect(picker().selectedOptions[0]?.text).toBe("Small · actuel");
    await userEvent.click(within(list).getByRole("link", { name: /Fronde/ }));
    await receive(hello(1, "main", 0));
    expect(picker().value).toBe("large");
    expect(sent().map((message) => message.type)).toEqual(["hello", "hello", "hello"]);
  });

  it("requires confirmation if a chosen new conversation's destination disappeared", async () => {
    await open("/new");
    await receive(hello(1, "main", 0), withModels);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "large");
    await receive({ type: "threads", threads: [], providers: [{ id: "codex", name: "Codex", models: [] }] });
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Encore{Enter}");
    expect(sent()).toHaveLength(1);
    expect(screen.getByRole("alert").textContent).toContain("Codex · Modèle par défaut");
    await userEvent.click(screen.getByRole("button", { name: "Confirmer le choix affiché" }));
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toMatchObject({ type: "create", provider: "codex", text: "Encore" });
  });

  it("pins the default provider on the first attempt rather than retargeting a refused draft", async () => {
    await open("/new");
    await receive(hello(1, "main", 0), withModels);
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box(), "Ranger le garage{Enter}");
    const first = sent().at(-1);
    if (first?.type !== "create") throw new Error("no first attempt");
    expect(first.provider).toBe("claude");
    await receive(
      { type: "thread_refused", client_id: first.client_id, reason: "Fournisseur indisponible." },
      { type: "threads", threads: [], providers: [{ id: "codex", name: "Codex", models: [] }] },
    );
    expect(box().value).toBe("Ranger le garage");
    const count = sent().length;
    await userEvent.type(box(), "{Enter}");
    expect(sent()).toHaveLength(count);
    await userEvent.click(screen.getByRole("button", { name: "Confirmer le choix affiché" }));
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toMatchObject({ type: "create", provider: "codex", text: first.text });
  });

  it("keeps an explicit choice of the old model through a late acknowledgement", async () => {
    await open();
    await receive(hello(1, "main", 0), withModels);
    const picker = () => screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement;
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.selectOptions(picker(), "large");
    await userEvent.type(box(), "Premier{Enter}");
    const first = sent().at(-1);
    if (first?.type !== "send_on_model") throw new Error("no first attempt");
    await receive({ type: "sent_on_model", client_id: first.client_id, thread: 1, log_id: "main", seq: 1 }, user(1, first.text));
    // A native select can choose the precise model even when it follows the same one.
    expect(picker().selectedOptions[0]?.text).toBe("Small · actuel");
    await userEvent.selectOptions(picker(), "small");
    await receive(
      { ...withModels, threads: [summary(1, "Fronde", "10:00", { model: "large", can_choose_model: true })] },
      entry(2, { type: "turn_ended", outcome: "done" }),
    );
    expect(picker().value).toBe("small");
    await userEvent.type(box(), "Deuxième{Enter}");
    expect(sent().at(-1)).toMatchObject({ type: "send_on_model", provider: "claude", model: "small", text: "Deuxième" });
  });

  it("does not offer a model change in simple mode", async () => {
    await open();
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, simple: true }, withModels);
    expect(screen.queryByRole("combobox", { name: "Modèle" })).toBeNull();
  });

  it("links a sub-agent's result to its thread, and shows a refused message", async () => {
    await open();
    await receive(
      hello(1, "main", 0),
      entry(1, { type: "child_ended", thread: 3, title: "Mesurer", outcome: "done", summary: "x" }),
      { type: "thread_refused", thread: 9, reason: "Conversation introuvable." },
    );
    expect(screen.getByRole("link", { name: "Mesurer" }).getAttribute("href")).toBe("/t/3");
    expect(screen.getByRole("alert").textContent).toContain("Conversation introuvable.");
    await userEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("offers no sign-out when the node asks for no password", async () => {
    await open();
    await receive(hello(1, "main", 0));
    expect(screen.getByRole("button", { name: "Se déconnecter" })).toBeTruthy();
    await receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, no_sign_in: true });
    expect(screen.queryByRole("button", { name: "Se déconnecter" })).toBeNull();
  });

  it("hides the subscription meter when there are no accounts or readings", async () => {
    await open();
    await receive(hello(1, "main", 0), { type: "usage", reserve: 30, accounts: [], usage: [] });
    expect(screen.queryByRole("button", { name: /^Abonnements/ })).toBeNull();
  });

  it("only identifies a subscription after opening its own row", async () => {
    await open();
    const accounts = [
      { account: "claude", provider: "claude", running: 2, idle: 3, queued: 1 },
      { account: "spare", provider: "claude", running: 0, idle: 0, queued: 0 },
    ];
    await receive(hello(1, "main", 0));
    expect(screen.queryByRole("button", { name: /Abonnement/ })).toBeNull();
    await receive({ type: "usage", reserve: 30, accounts, usage: [] });
    const pill = screen.getByRole("button", { name: "Abonnements" });
    const at = new Date().toISOString();
    await receive({
      type: "usage",
      reserve: 30,
      accounts,
      usage: [{
        account: "claude",
        known_since: at,
        windows: [{ kind: "session", used: 0.72, as_of: at, resets_at: new Date(Date.now() + 60_000).toISOString() }],
      }],
    });
    expect(pill.textContent).toBe("Abonnements");
    expect(pill.dataset.level).toBeUndefined();
    await userEvent.click(pill);
    const panel = screen.getByRole("group", { name: "Utilisation des abonnements" });
    expect(panel.textContent).toContain("2 en cours, 3 au repos, 1 en attente");
    expect(panel.textContent).not.toContain("72 %");
    await userEvent.click(within(panel).getByRole("button", { name: "Claude · claude" }));
    expect(within(panel).getByRole("meter", { name: /Claude · claude · 5 h/ }).getAttribute("value")).toBe("72");
    expect(panel.textContent).toContain("Tâches de fond en pause");
    await userEvent.click(within(panel).getByRole("button", { name: "Claude · spare" }));
    expect(panel.textContent).toContain("Aucun relevé disponible.");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("group", { name: "Utilisation des abonnements" })).toBeNull();
  });

  it("says that it reconnects, and sends nothing meanwhile", async () => {
    await open();
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "brouillon");
    await act(async () => {
      FakeSocket.last().drop(1006);
    });
    expect(screen.getByRole("status").textContent).toBe("Reconnexion…");
    expect(screen.getByRole("button", { name: "Envoyer" }).hasAttribute("disabled")).toBe(true);
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "{Enter}");
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("brouillon");
  });

  it("lists the waiting cards in the tray, and scrolls to the one picked", async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled(this.id);
    };
    await open();
    await receive(
      hello(1, "main", 0),
      SEVERAL,
      user(1, "Salut"),
      entry(2, {
        type: "request",
        id: 7,
        card: { kind: "permission", title: "Lancer la sauvegarde", options: [] },
        woken_by: { thread: 3, title: "Mesurer" },
        carries: 1,
      }),
    );
    const tray = screen.getByRole("navigation", { name: "Demandes en attente" });
    expect(within(tray).getByRole("status").textContent).toBe("2 demandes en attente");
    expect(within(tray).getByRole("link", { name: "Garage (1)" }).getAttribute("href")).toBe("/t/2");
    await userEvent.click(within(tray).getByRole("button", { name: "Lancer la sauvegarde" }));
    expect(scrolled).toHaveBeenCalledWith("request-7");
    expect(screen.getByText("Tour lancé par le résultat du sous-agent « Mesurer » (#3)")).toBeTruthy();
    expect(screen.getByText("Ce tour transmet 1 résultat de sous-agent")).toBeTruthy();
    expect(document.title).toBe("(2) Fronde");
  });

  it("goes back from the list to the shown thread, and shows a refusal there too", async () => {
    await open("/t/4");
    await receive(hello(4, "quatre", 0), SEVERAL);
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    expect(location.pathname).toBe("/threads");
    await receive({ type: "thread_refused", thread: 9, reason: "Conversation introuvable." });
    expect(screen.getByRole("alert").textContent).toContain("Conversation introuvable.");
    expect(screen.getByRole("heading", { name: "Conversations" })).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    expect(location.pathname).toBe("/t/4");
  });

  it("translates the focused link back to the current conversation when the list language changes", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    await open("/t/4");
    await receive(hello(4, "quatre", 0), SEVERAL);
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    screen.getByRole("link", { name: "Retour à la conversation" }).focus();
    languages.mockReturnValue(["en"]);
    act(() => { window.dispatchEvent(new Event("languagechange")); });
    expect(screen.getByRole("link", { name: "Back to conversation" })).toBe(document.activeElement);
    await userEvent.keyboard("{Enter}");
    expect(location.pathname).toBe("/t/4");
  });

  it("keeps every action a link or a button with a name, and arrow keys move along the list", async () => {
    await open("/t/2");
    await receive(hello(2, "deux", 0), SEVERAL);
    for (const control of document.querySelectorAll("a, button")) {
      const name = control.getAttribute("aria-label") ?? control.textContent;
      expect(name?.trim(), control.outerHTML).toBeTruthy();
    }
    const resize = screen.getByRole("separator", { name: "Largeur des conversations" });
    expect(resize.tabIndex).toBe(0);
    expect(document.querySelectorAll("[tabindex]")).toHaveLength(1);
    for (const icon of document.querySelectorAll("svg")) expect(icon.getAttribute("aria-hidden")).toBe("true");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    const garage = within(list).getByRole("link", { name: /^Garage/ });
    expect(garage.getAttribute("aria-current")).toBe("page");
    garage.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement?.getAttribute("href")).toBe("/t/3");
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(garage);
    expect(screen.queryByRole("button", { name: /^Abonnement/ })).toBeNull();
  });
});
