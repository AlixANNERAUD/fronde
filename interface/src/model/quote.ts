// Passages of the agent's replies that the next message quotes. A quote travels in the message's
// own text, as a Markdown blockquote followed by its comment, so the agent reads it as written.

import { HIDDEN, trim } from "../protocol/check";

/** The most quotes one message carries. */
export const MAX_QUOTES = 8;
/** The longest quoted passage, in characters. */
export const MAX_QUOTE = 2000;
/** The longest comment on a quote, in UTF-16 units, as a text field counts them. */
export const MAX_COMMENT = 1000;

export type DraftQuote = { key: number; text: string; comment: string };

/**
 * A selected passage as it is quoted: without hidden characters, which could carry words nobody
 * sees back to the agent, and cut at [`MAX_QUOTE`].
 */
export function passage(raw: string): string {
  const shown = Array.from(raw.replace(/\r\n?/g, "\n"))
    .filter((character) => character === "\n" || character === "\t" || !HIDDEN.test(character))
    .join("");
  const text = Array.from(trim(shown.replace(/[ \t]+$/gm, "").replace(/\n{3,}/g, "\n\n")));
  return text.length <= MAX_QUOTE ? text.join("") : `${text.slice(0, MAX_QUOTE - 1).join("")}…`;
}

/** The text to send: each quote and its comment, then the message. */
export function quoteMessage(quotes: readonly DraftQuote[], message: string): string {
  const blocks = quotes.flatMap(({ text, comment }) => {
    const quoted = text
      .split("\n")
      .map((line) => (line === "" ? ">" : `> ${line}`))
      .join("\n");
    return [quoted, trim(comment)];
  });
  return [...blocks, message].filter((block) => block !== "").join("\n\n");
}

export type Part = { quote: boolean; text: string };

/**
 * A message of the owner's as its bubble shows it: its blockquotes apart from the rest, which
 * stays as typed. A `>` inside a code fence is code.
 */
export function splitQuotes(text: string): Part[] {
  const parts: { quote: boolean; lines: string[] }[] = [];
  let fenced = false;
  for (const line of text.split("\n")) {
    const quote = !fenced && /^>( |$)/.test(line);
    if (!quote && /^ {0,3}(```|~~~)/.test(line)) fenced = !fenced;
    let part = parts.at(-1);
    if (part?.quote !== quote) {
      part = { quote, lines: [] };
      parts.push(part);
    }
    part.lines.push(quote ? line.slice(2) : line);
  }
  if (!parts.some((part) => part.quote)) return [{ quote: false, text }];
  // The blank lines around a quote only separate it.
  return parts
    .map(({ quote, lines }) => ({ quote, text: quote ? lines.join("\n") : lines.join("\n").replace(/^\n+|\n+$/g, "") }))
    .filter((part) => part.quote || part.text !== "");
}

const element = (node: Node) => (node instanceof Element ? node : node.parentElement);

/** The agent's message a selection lies in, and the part of the selection inside it. */
export function quotable(selection: Selection | null): { root: Element; range: Range } | undefined {
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) return undefined;
  const range = selection.getRangeAt(0).cloneRange();
  const root = element(range.startContainer)?.closest("[data-quotable]");
  if (!root) return undefined;
  if (!root.contains(range.endContainer)) {
    // Selecting a last paragraph whole often ends the selection just past the message.
    const beyond = range.cloneRange();
    beyond.setStart(root, root.childNodes.length);
    if (trim(beyond.toString()) !== "") return undefined;
    range.setEnd(root, root.childNodes.length);
  }
  // A formula is quoted whole: half of its drawing says nothing.
  // A displayed formula keeps its wrapper, which tells `rangeText` to fence it with `$$`.
  const formula = (node: Node) => element(node)?.closest(".katex-display") ?? element(node)?.closest(".katex");
  const first = formula(range.startContainer);
  if (first) range.setStartBefore(first);
  const last = formula(range.endContainer);
  if (last) range.setEndAfter(last);
  return { root, range };
}

/** What a range says: formulas as their source, without the buttons of the code blocks. */
export function rangeText(range: Range): string {
  const copy = range.cloneContents();
  for (const extra of copy.querySelectorAll("figcaption, button, [aria-live]")) extra.remove();
  for (const formula of copy.querySelectorAll(".katex")) {
    const source = formula.querySelector('annotation[encoding="application/x-tex"]')?.textContent;
    if (source === undefined || source === null) continue;
    const display = formula.closest(".katex-display");
    const fence = display ? "$$" : "$";
    (display ?? formula).replaceWith(`${fence}${source}${fence}`);
  }
  return passage(copy.textContent ?? "");
}

/** The quotes of one chat's message being written; they outlive the composer, as its files do. */
export class DraftQuotes {
  items: readonly DraftQuote[] = [];
  /** Why the last quote was left out, in French. */
  notice: string | undefined;
  private version = 0;
  private next = 0;
  /** The quote just added, whose comment field takes the focus once. */
  private added: number | undefined;
  private readonly listeners = new Set<() => void>();

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  readonly snapshot = () => this.version;

  add(text: string): void {
    if (this.items.length >= MAX_QUOTES) {
      this.notice = `${MAX_QUOTES} citations au plus par message.`;
    } else {
      this.added = ++this.next;
      this.items = [...this.items, { key: this.added, text, comment: "" }];
    }
    this.changed();
  }

  /** Whether `key` was just added, saying so only once. */
  takeFocus(key: number): boolean {
    if (this.added !== key) return false;
    this.added = undefined;
    return true;
  }

  comment(key: number, comment: string): void {
    this.items = this.items.map((item) => (item.key === key ? { ...item, comment } : item));
    this.changed();
  }

  remove(key: number): void {
    this.items = this.items.filter((item) => item.key !== key);
    this.notice = undefined;
    this.changed();
  }

  clear(): void {
    this.items = [];
    this.notice = undefined;
    this.changed();
  }

  private changed(): void {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }
}
