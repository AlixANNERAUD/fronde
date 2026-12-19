// Quoting the agent's replies, over a socket the test plays the server on.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { quoteMessage } from "./model/quote";
import type { ServerMsg } from "./protocol/generated";
import { assistant, ended, entry, hello, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";
import { FakeUpload } from "./test-upload";

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

/** The chat with a question and its answer in two paragraphs. */
async function open() {
  history.pushState(null, "", "/");
  render(<App />);
  await act(async () => FakeSocket.last().open());
  await receive(
    { type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true },
    user(1, "Alors ?"),
    assistant(2, "Le garage fait 12 m².\n\nLa porte mesure 2 m."),
    ended(3),
  );
}

const sent = () => FakeSocket.last().sent;
const conversation = () => screen.getByRole("list", { name: "Conversation" });
const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
const chips = () => screen.queryByRole("list", { name: "Citations à envoyer" });
const quoteButton = () => screen.queryByRole("button", { name: "Citer la sélection" });
const asideButton = () => screen.queryByRole("button", { name: "Ouvrir un aparté avec la sélection" });
const ask = () => screen.getByRole("button", { name: "Envoyer dans une nouvelle conversation" }) as HTMLButtonElement;
const providers = [
  { id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] },
  { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }] },
];
const list = (offered = providers): ServerMsg => ({
  type: "threads",
  threads: [summary(1, "Fronde")],
  providers: offered,
});

/** The text node of the conversation that holds `words`. */
function textOf(words: string): Text {
  const walker = document.createTreeWalker(conversation(), NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    if (node.textContent?.includes(words)) return node as Text;
  }
  throw new Error(`no text holds ${words}`);
}

/** Selects from the start of `first` to the end of `last`, as a mouse or a long press would. */
async function select(first: string, last = first) {
  const range = document.createRange();
  const start = textOf(first);
  const end = textOf(last);
  range.setStart(start, start.data.indexOf(first));
  range.setEnd(end, end.data.indexOf(last) + last.length);
  await selectRange(range);
}

async function selectRange(range: Range) {
  await act(async () => {
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    document.dispatchEvent(new Event("selectionchange"));
  });
}

async function collapse() {
  await act(async () => {
    document.getSelection()!.removeAllRanges();
    document.dispatchEvent(new Event("selectionchange"));
  });
}

async function quote(first: string, last?: string) {
  await select(first, last);
  await userEvent.click(quoteButton()!);
}

describe("quoting a reply", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    document.getSelection()?.removeAllRanges();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("sends the quotes and their comments in the message", async () => {
    await open();
    expect(quoteButton()).toBeNull();
    await quote("fait 12 m².");
    expect(quoteButton()).toBeNull();
    expect(within(chips()!).getByText("fait 12 m².")).toBeTruthy();
    // The comment of the new quote is next.
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Commentaire sur la citation 1" }));
    await userEvent.keyboard("Tu es sûr ?");
    await quote("La porte", "2 m.");
    await userEvent.type(box(), "Merci{Enter}");
    const attempt = sent().at(-1);
    if (attempt?.type !== "send_with_receipt") throw new Error("no receipt requested");
    expect(attempt).toEqual({
      type: "send_with_receipt",
      client_id: expect.any(String),
      log_id: "main",
      last_seq: 3,
      thread: 1,
      text:
        "[quote-1] [quote-2]\n\nMerci\n\n<quotes>\n" +
        '[{"id":"quote-1","text":"fait 12 m².","comment":"Tu es sûr ?","prefix":"Le garage ","suffix":"\\nLa porte mesure 2 m.","seq":2},' +
        '{"id":"quote-2","text":"La porte mesure 2 m.","prefix":"Le garage fait 12 m².\\n","suffix":"","seq":2}]' +
        "\n</quotes>",
    });
    await receive({ type: "thread_refused", thread: 1, client_id: attempt.client_id, reason: "Occupé." });
    expect(box().value).toBe("Merci");
    expect(within(chips()!).getByDisplayValue("Tu es sûr ?")).toBeTruthy();
    await userEvent.type(box(), "{Enter}");
    const retry = sent().at(-1);
    if (retry?.type !== "send_with_receipt") throw new Error("no retry");
    expect(retry.text).toBe(attempt.text);
    await receive({ type: "sent", thread: 1, client_id: retry.client_id, log_id: "main", seq: 4 });
    expect(chips()).toBeNull();
    expect(box().value).toBe("");
  });

  it("relabels open draft quotes without changing their text, comment or focus", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr-FR"]);
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const person = userEvent.setup();
    await open();
    await person.type(box(), "Brouillon");
    await quote("Le garage");
    await quote("La porte");
    const first = screen.getByRole<HTMLInputElement>("textbox", { name: "Commentaire sur la citation 1" });
    const second = screen.getByRole<HTMLInputElement>("textbox", { name: "Commentaire sur la citation 2" });
    await person.type(first, "Vérifie la surface");
    await person.type(second, "Même mesure ?");
    second.setSelectionRange(0, 4);

    languages.mockReturnValue(["en-GB"]);
    act(() => window.dispatchEvent(new Event("languagechange")));
    expect(document.documentElement.lang).toBe("en");
    const english = within(screen.getByRole("list", { name: "Quotes to send" }));
    expect(english.getByText("Le garage")).toBeTruthy();
    expect(english.getByText("La porte")).toBeTruthy();
    expect(english.getByRole("textbox", { name: "Comment on quote 1" })).toBe(first);
    expect(english.getByRole("textbox", { name: "Comment on quote 2" })).toBe(second);
    expect(english.getAllByPlaceholderText("Optional comment")).toEqual([first, second]);
    expect(document.activeElement).toBe(second);
    expect([second.selectionStart, second.selectionEnd]).toEqual([0, 4]);
    expect(first.value).toBe("Vérifie la surface");

    await person.click(english.getByRole("button", { name: "Remove quote 1" }));
    expect(english.queryByText("Le garage")).toBeNull();
    expect(english.getByRole("textbox", { name: "Comment on quote 1" })).toBe(second);
    languages.mockReturnValue(["fr-FR"]);
    act(() => window.dispatchEvent(new Event("languagechange")));
    expect(within(chips()!).getByRole("textbox", { name: "Commentaire sur la citation 1" })).toBe(second);
    expect(second.value).toBe("Même mesure ?");
    expect(box().value).toBe("Brouillon");
    expect(sent()).toEqual([{ type: "hello", thread: 1, last_seq: 0 }]);
    expect(fetch).not.toHaveBeenCalled();
  });

  it("keeps quotes and files together above the editor without losing focus or submitting", async () => {
    FakeUpload.install();
    const person = userEvent.setup();
    await open();
    await person.type(box(), "Brouillon");
    await quote("Le garage");
    const field = screen.getByRole("textbox", { name: "Commentaire sur la citation 1" });
    await person.keyboard("Détail");
    const names = ["a.txt", "b.txt", "c.txt"];
    const files = names.map(name => new File(["x"], name, { type: "text/plain" }));
    fireEvent.change(screen.getByTestId("files"), { target: { files } });
    await act(async () => { FakeUpload.all.forEach((upload, i) => upload.keep(`file${i}`)); });

    // Both lists share the scroll area, but the editor and its actions stay outside it.
    const context = chips()!.parentElement!;
    expect(context.contains(screen.getByRole("list", { name: "Fichiers à envoyer" }))).toBe(true);
    expect(context.contains(box())).toBe(false);
    expect(context.contains(screen.getByRole("button", { name: "Envoyer" }))).toBe(false);
    expect(document.activeElement).toBe(field);
    for (const name of ["la citation 1", ...names]) {
      await person.tab();
      expect(document.activeElement).toBe(within(context).getByRole("button", { name: `Retirer ${name}` }));
    }
    await person.tab();
    expect(document.activeElement).toBe(box());
    expect(box().value).toBe("Brouillon");
    expect(sent().map(message => message.type)).toEqual(["hello"]);
    await person.keyboard("{Enter}");
    expect(sent().at(-1)).toMatchObject({
      type: "send_with_receipt", attachments: ["file0", "file1", "file2"],
      text: expect.stringContaining('"text":"Le garage","comment":"Détail"'),
    });
  });

  it("keeps a history warning with the files when a decision and a failed upload remain", async () => {
    FakeUpload.install();
    await open();
    await quote("Le garage");
    await userEvent.type(box(), "Brouillon");
    const files = ["a.txt", "b.txt", "c.txt", "failed.txt"].map(name => new File(["x"], name));
    fireEvent.change(screen.getByTestId("files"), { target: { files } });
    await act(async () => {
      FakeUpload.all.slice(0, 3).forEach((upload, i) => upload.keep(`file${i}`));
      FakeUpload.all[3]!.refuse(413);
    });
    await receive(hello(1, "new", 0), hello(1, "new", 0), list(), user(1, "Autre"), entry(2, {
      type: "request",
      id: 8,
      card: { kind: "permission", title: "Changes?", options: [{ id: "yes", kind: "allow_once" }] },
    }));

    expect(chips()).toBeNull();
    expect(box().value).toBe("Brouillon");
    expect(sent().every(({ type }) => type === "hello")).toBe(true);
    const warning = screen.getByText(/L’historique a changé/);
    const failed = screen.getByRole("button", { name: "Retirer failed.txt" });
    expect(failed.closest(".chat-review")).not.toBeNull();
    expect(warning.closest(".draft-context")?.contains(failed)).toBe(true);
  });

  it("removes quoted replies from a reset history, even when the next reply reuses the event number", async () => {
    await open();
    await quote("Le garage");
    await userEvent.type(box(), "Brouillon");
    await receive(hello(1, "main", 0), hello(1, "main", 0), user(1, "Autre"), assistant(2, "Le salon."), ended(3));
    expect(chips()).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("L’historique a changé");
    expect(box().value).toBe("Brouillon");
    expect(sent().every(({ type }) => type === "hello")).toBe(true);
    await quote("Le salon");
    await userEvent.type(box(), "{Enter}");
    const next = sent().at(-1);
    if (next?.type !== "send") throw new Error("no send");
    expect(next.text).toContain("Le salon");
    expect(next.text).not.toContain("Le garage");
  });

  it("starts a separate conversation with only the reviewed selection, even during a turn", async () => {
    await open();
    await receive(
      list(),
      user(4, "Question privée"),
      assistant(5, "Avant : accueil. Après : détail privé."),
      entry(6, {
        type: "request",
        id: 8,
        card: { kind: "permission", title: "Dossier privé", options: [{ id: "yes", kind: "allow_once" }] },
      }),
    );
    await userEvent.type(box(), "Brouillon privé");
    await select("accueil");
    expect(asideButton()).not.toBeNull();
    await userEvent.click(asideButton()!);
    expect(screen.getByText("accueil").tagName).toBe("BLOCKQUOTE");
    expect(ask().disabled).toBe(true);
    const question = screen.getByRole("textbox", { name: "Question de l’aparté" });
    expect(document.activeElement).toBe(question);
    await userEvent.type(question, "Traduction ?{Enter}");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "Codex");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "Sol");
    expect(sent()).toHaveLength(1);
    await userEvent.click(ask());
    expect(sent()).toHaveLength(2);
    expect(sent()[1]).toEqual({
      type: "create",
      provider: "codex",
      model: "sol",
      client_id: expect.any(String),
      text: '[quote-1]\n\nTraduction ?\n\n<quotes>\n[{"id":"quote-1","text":"accueil","prefix":"","suffix":""}]\n</quotes>',
    });
    expect(ask().disabled).toBe(true);
    await userEvent.click(ask());
    expect(sent()).toHaveLength(2);
    const create = sent()[1]!;
    if (create.type !== "create") throw new Error("no thread created");
    await receive({ type: "created", thread: 7, client_id: create.client_id });
    expect(location.pathname).toBe("/t/7");
    expect(sent().at(-1)).toMatchObject({ type: "hello", thread: 7 });
  });

  it("keeps a refused aside for correction, and cancellation restores the original draft and quotes", async () => {
    await open();
    await receive(list());
    await userEvent.type(box(), "En attente");
    await quote("Le garage");
    await act(async () => (document.activeElement as HTMLElement).blur());
    await select("La porte");
    await userEvent.tab();
    await userEvent.tab();
    expect(document.activeElement).toBe(asideButton());
    await userEvent.keyboard("{Enter}");
    await userEvent.keyboard("Largeur ?");
    await userEvent.click(ask());
    const create = sent().at(-1)!;
    if (create.type !== "create") throw new Error("no thread created");
    await receive({ type: "thread_refused", client_id: create.client_id, reason: "Indisponible" });
    expect(screen.getByDisplayValue("Largeur ?")).toBeTruthy();
    expect(ask().disabled).toBe(false);
    await userEvent.click(screen.getByRole("button", { name: "Annuler l’aparté" }));
    expect(box().value).toBe("En attente");
    await waitFor(() => expect(document.activeElement).toBe(box()));
    expect(within(chips()!).getByText("Le garage")).toBeTruthy();
    expect(sent()).toHaveLength(2);
  });

  it("can still stop the original turn without submitting or dropping the question", async () => {
    await open();
    await receive(list(), user(4, "Travaille"));
    await select("Le garage");
    await userEvent.click(asideButton()!);
    await userEvent.keyboard("Pourquoi ?");
    await userEvent.click(screen.getByRole("button", { name: "Arrêter la réponse en cours" }));
    expect(sent().slice(1)).toEqual([{ type: "cancel", thread: 1 }]);
    await receive(ended(5, "cancelled"));
    expect(screen.getByDisplayValue("Pourquoi ?")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Arrêter la réponse en cours" })).toBeNull();
  });

  it("never silently sends to another provider when the destination disappears", async () => {
    await open();
    await receive(list());
    await select("Le garage");
    await userEvent.click(asideButton()!);
    await userEvent.keyboard("Où ?");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "Codex");
    await receive(list(providers.slice(0, 1)));
    expect(ask().disabled).toBe(true);
    expect(sent()).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Confirmer le choix affiché" }));
    await userEvent.click(ask());
    expect(sent().at(-1)).toMatchObject({ type: "create", provider: "claude" });
  });

  it("requires a visible question without stripping format characters inside legitimate text", async () => {
    await open();
    await receive(list());
    await select("Le garage");
    await userEvent.click(asideButton()!);
    const question = screen.getByRole("textbox", { name: "Question de l’aparté" });
    for (const invisible of ["\u200B", " \u2066\u200D\u2069\n", "\uFE0F", "\u034F"]) {
      fireEvent.change(question, { target: { value: invisible } });
      expect(ask().disabled).toBe(true);
    }
    expect(sent()).toHaveLength(1);
    fireEvent.change(question, { target: { value: "👩‍💻 ?" } });
    await userEvent.click(ask());
    expect(sent().at(-1)).toMatchObject({ type: "create", text: expect.stringContaining("👩‍💻 ?") });
  });

  it("offers asides only in developer mode and only with a known destination", async () => {
    await open();
    await select("Le garage");
    expect(asideButton()).toBeNull();
    await receive(list());
    await select("Le garage");
    expect(asideButton()).not.toBeNull();
    await receive({ type: "hello", thread: 1, log_id: "main", last_seq: 3, simple: true });
    await select("Le garage");
    expect(asideButton()).toBeNull();
    expect(quoteButton()).not.toBeNull();
  });

  it("quotes across paragraphs, and sends a quote alone", async () => {
    await open();
    await quote("12 m².", "La porte");
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toMatchObject({
      text: expect.stringContaining('[quote-1]\n\n<quotes>\n[{"id":"quote-1","text":"12 m².\\nLa porte",'),
    });
  });

  it("removes a quote", async () => {
    await open();
    await quote("Le garage");
    await quote("La porte");
    await userEvent.click(screen.getByRole("button", { name: "Retirer la citation 1" }));
    expect(within(chips()!).getAllByRole("listitem")).toHaveLength(1);
    expect(within(chips()!).getByText("La porte")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Retirer la citation 1" }));
    expect(chips()).toBeNull();
    expect((screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("puts the button after the message, where the keyboard reaches it", async () => {
    await open();
    await select("Le garage");
    const button = quoteButton()!;
    const message = textOf("Le garage").parentElement!.closest("[data-quotable]")!;
    expect(message.closest("li")).toBe(button.closest("li"));
    expect(message.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // The Tab after a selection goes to it, not to the page's next control.
    await userEvent.tab();
    expect(document.activeElement).toBe(button);
    await userEvent.keyboard("{Enter}");
    expect(within(chips()!).getByText("Le garage")).toBeTruthy();
  });

  it("leaves Tab to a field that has the focus", async () => {
    await open();
    await select("Le garage");
    await act(async () => box().focus());
    await userEvent.tab();
    expect(document.activeElement).not.toBe(quoteButton());
  });

  it("offers nothing outside one reply of the agent", async () => {
    await open();
    await select("Alors");
    expect(quoteButton()).toBeNull();
    const range = document.createRange();
    range.setStart(textOf("Alors"), 0);
    range.setEnd(textOf("garage"), 6);
    await selectRange(range);
    expect(quoteButton()).toBeNull();
  });

  it("keeps the button for the tap that ends the selection, then drops it", async () => {
    await open();
    await select("Le garage");
    await collapse();
    expect(quoteButton()).not.toBeNull();
    await waitFor(() => expect(quoteButton()).toBeNull());
    await select("Le garage");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(quoteButton()).toBeNull();
  });

  it("shows the quotes of a sent message above its words, without markers or JSON", async () => {
    await open();
    const quotes = [
      { key: 1, text: "fait **12** m²", comment: "Tu es *sûr* ?", prefix: "", suffix: "", seq: 2 },
      { key: 2, text: "La porte", comment: "", prefix: "", suffix: "" },
    ];
    await receive(user(4, quoteMessage(quotes, "Merci *bien*")));
    const first = within(conversation()).getByText("fait **12** m²");
    expect(first.tagName).toBe("BLOCKQUOTE");
    const comment = within(conversation()).getByText("Tu es *sûr* ?");
    const message = within(conversation()).getByText("Merci *bien*");
    expect(first.compareDocumentPosition(comment) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(comment.compareDocumentPosition(message) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(conversation().querySelectorAll("blockquote")).toHaveLength(2);
    expect(conversation().textContent).not.toMatch(/\[quote-|<quotes>|"id"/);
  });

  it("shows a malformed block and a typed blockquote as typed", async () => {
    await open();
    const broken = "[quote-1]\n\n<quotes>\n[{]\n</quotes>";
    await receive(user(4, broken), ended(5), user(6, "> cité\n\nMerci"));
    const shown = Array.from(conversation().querySelectorAll("span.whitespace-pre-wrap"), (node) => node.textContent);
    expect(shown).toContain(broken);
    expect(shown).toContain("> cité\n\nMerci");
    expect(conversation().querySelector("blockquote")).toBeNull();
  });
});
