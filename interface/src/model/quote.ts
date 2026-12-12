// Passages of the agent's replies that the next message quotes. A quote travels in the message's
// own text: a marker per quote, the owner's words, then the quotes as JSON between `<quotes>`
// tags, so the agent cannot take a comment for the message.

import { HIDDEN, trim } from "../protocol/check";

/** The most quotes one message carries. */
export const MAX_QUOTES = 8;
/** The longest quoted passage, in characters. */
export const MAX_QUOTE = 2000;
/** The longest comment on a quote, in UTF-16 units, as a text field counts them. */
export const MAX_COMMENT = 1000;
/** The most characters of the reply kept on each side of a passage, to find it again. */
export const MAX_CONTEXT = 32;

/** A passage of a reply, with the reply's text around it and the reply's event number. */
export type Passage = { text: string; prefix: string; suffix: string; seq?: number };

// A diff's log ID is local to the draft; quoteMessage sends the passage, not the ID.
export type DraftQuote = Passage & { key: number; comment: string; reviewLogId?: string };

/** One quote as the message carries it. */
export type Quoted = Passage & { id: string; comment?: string };

/** `raw` without hidden characters, which could carry words nobody sees back to the agent. */
function visible(raw: string): string {
  return Array.from(raw.replace(/\r\n?/g, "\n"))
    .filter((character) => character === "\n" || character === "\t" || !HIDDEN.test(character))
    .join("");
}

/** A selected passage as it is quoted: visible, and cut at [`MAX_QUOTE`]. */
export function passage(raw: string): string {
  const text = Array.from(trim(visible(raw).replace(/[ \t]+$/gm, "").replace(/\n{3,}/g, "\n\n")));
  return text.length <= MAX_QUOTE ? text.join("") : `${text.slice(0, MAX_QUOTE - 1).join("")}…`;
}

const markers = (count: number) => Array.from({ length: count }, (_, index) => `[quote-${index + 1}]`).join(" ");

function write(quotes: readonly Quoted[], message: string): string {
  // A `<` is escaped, so that no passage or comment can close the block early.
  const list = JSON.stringify(quotes).replace(/</g, "\\u003c");
  const blocks = [markers(quotes.length), message, `<quotes>\n${list}\n</quotes>`];
  return blocks.filter((block) => block !== "").join("\n\n");
}

/** The text to send: the quotes' markers, the message, then the quotes. */
export function quoteMessage(drafts: readonly DraftQuote[], message: string): string {
  if (drafts.length === 0) return message;
  const quotes = drafts.map(({ text, comment, prefix, suffix, seq }, index) =>
    quoted(`quote-${index + 1}`, text, trim(comment), prefix, suffix, seq),
  );
  return write(quotes, message);
}

/** A quote with its fields in the order the message writes them. */
function quoted(
  id: string,
  text: string,
  comment: string,
  prefix: string,
  suffix: string,
  seq: number | undefined,
): Quoted {
  return { id, text, ...(comment !== "" && { comment }), prefix, suffix, ...(seq !== undefined && { seq }) };
}

/** One element of the JSON list, rebuilt as [`quoteMessage`] writes it. */
function read(value: unknown, index: number): Quoted | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const { text, comment = "", prefix, suffix, seq } = value as Record<string, unknown>;
  if (typeof text !== "string" || typeof comment !== "string") return undefined;
  if (typeof prefix !== "string" || typeof suffix !== "string") return undefined;
  if (seq !== undefined && typeof seq !== "number") return undefined;
  return quoted(`quote-${index + 1}`, text, comment, prefix, suffix, seq);
}

/**
 * The quotes and the words of a message that [`quoteMessage`] wrote; `undefined` for any other
 * text, which shows as typed.
 */
export function readQuotes(text: string): { quotes: Quoted[]; message: string } | undefined {
  const block = /\n<quotes>\n([^\n\r]*)\n<\/quotes>$/.exec(text);
  if (!block) return undefined;
  let list: unknown;
  try {
    list = JSON.parse(block[1]!);
  } catch {
    return undefined;
  }
  if (!Array.isArray(list) || list.length === 0) return undefined;
  const quotes = list.map(read);
  if (!quotes.every((quote) => quote !== undefined)) return undefined;
  const message = text.slice(markers(quotes.length).length + 2, Math.max(block.index - 1, 0));
  // Writing it again checks the rest: the markers, the ids, the blank lines and the escapes.
  return write(quotes, message) === text ? { quotes, message } : undefined;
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

/** What a range says: formulas as their source, without the buttons of the code blocks. A file's
 * path is a button too, and stays. */
export function rangeText(range: Range): string {
  return passage(source(range));
}

function source(range: Range): string {
  const copy = range.cloneContents();
  for (const extra of copy.querySelectorAll("figcaption, button:not(.markdown-file), [aria-live]")) extra.remove();
  for (const formula of copy.querySelectorAll(".katex")) {
    const source = formula.querySelector('annotation[encoding="application/x-tex"]')?.textContent;
    if (source === undefined || source === null) continue;
    const display = formula.closest(".katex-display");
    const fence = display ? "$$" : "$";
    (display ?? formula).replaceWith(`${fence}${source}${fence}`);
  }
  return copy.textContent ?? "";
}

/** The passage that `range` selects in the reply `root`, as a quote keeps it. */
export function quotedPassage(root: Element, range: Range): Passage {
  const side = (limit: (whole: Range) => void) => {
    const whole = root.ownerDocument.createRange();
    whole.selectNodeContents(root);
    limit(whole);
    return visible(source(whole));
  };
  const selected = visible(source(range));
  // The blank the passage loses at its ends belongs to what surrounds it.
  const before = side((whole) => whole.setEnd(range.startContainer, range.startOffset));
  const after = side((whole) => whole.setStart(range.endContainer, range.endOffset));
  const lead = /^\p{White_Space}*/u.exec(selected)![0];
  const trail = /\p{White_Space}*$/u.exec(selected)![0];
  const seq = root.closest<HTMLElement>("[data-seq]")?.dataset.seq;
  return {
    text: passage(selected),
    prefix: Array.from(before + lead).slice(-MAX_CONTEXT).join(""),
    suffix: Array.from(trail + after).slice(0, MAX_CONTEXT).join(""),
    ...(seq !== undefined && { seq: Number(seq) }),
  };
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

  add(quoted: Passage, reviewLogId?: string): void {
    if (this.items.length >= MAX_QUOTES) {
      this.notice = `${MAX_QUOTES} citations au plus par message.`;
    } else {
      this.added = ++this.next;
      this.items = [...this.items, {
        ...quoted, key: this.added, comment: "",
        ...(reviewLogId !== undefined && { reviewLogId }),
      }];
    }
    this.changed();
  }

  keepReview(logId: string): void {
    const kept = this.items.filter((item) => item.reviewLogId === undefined || item.reviewLogId === logId);
    if (kept.length === this.items.length) return;
    this.items = kept;
    if (!kept.some((item) => item.key === this.added)) this.added = undefined;
    this.notice = "Les citations de modifications d’une autre conversation ont été retirées.";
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
