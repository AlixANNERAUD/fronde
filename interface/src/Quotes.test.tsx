// Quoting the agent's replies, over a socket the test plays the server on.

import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { quoteMessage } from "./model/quote";
import type { ServerMsg } from "./protocol/generated";
import { assistant, ended, hello, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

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
    hello(1, "main", 0),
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
    expect(sent().at(-1)).toEqual({
      type: "send",
      thread: 1,
      text:
        "[quote-1] [quote-2]\n\nMerci\n\n<quotes>\n" +
        '[{"id":"quote-1","text":"fait 12 m².","comment":"Tu es sûr ?","prefix":"Le garage ","suffix":"\\nLa porte mesure 2 m.","seq":2},' +
        '{"id":"quote-2","text":"La porte mesure 2 m.","prefix":"Le garage fait 12 m².\\n","suffix":"","seq":2}]' +
        "\n</quotes>",
    });
    expect(chips()).toBeNull();
    expect(box().value).toBe("");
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
