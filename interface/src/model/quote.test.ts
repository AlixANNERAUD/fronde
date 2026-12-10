import { describe, expect, it } from "vitest";
import { DraftQuotes, MAX_QUOTE, MAX_QUOTES, passage, quoteMessage, splitQuotes } from "./quote";

const draft = (text: string, comment = "") => ({ key: 1, text, comment });

describe("quotes", () => {
  it("cleans a passage of what nobody sees, and cuts a long one", () => {
    expect(passage("  a\u{200b}b\u{e0041}\u{202e}c \r\n\n\n\nd  ")).toBe("abc\n\nd");
    expect([...passage("é".repeat(MAX_QUOTE))]).toHaveLength(MAX_QUOTE);
    const cut = passage("😀".repeat(MAX_QUOTE + 1));
    expect([...cut]).toHaveLength(MAX_QUOTE);
    expect(cut.endsWith("😀…")).toBe(true);
  });

  it("writes each quote as a blockquote, its comment after it, then the message", () => {
    expect(quoteMessage([], "salut")).toBe("salut");
    expect(quoteMessage([draft("a\n\n> b", " pourquoi ? "), draft("c")], "et")).toBe(
      "> a\n>\n> > b\n\npourquoi ?\n\n> c\n\net",
    );
    expect(quoteMessage([draft("a")], "")).toBe("> a");
  });

  it("splits a message into its quotes and its words", () => {
    expect(splitQuotes("> a\n>\n> b\n\npourquoi ?\n\n> c\n\net")).toEqual([
      { quote: true, text: "a\n\nb" },
      { quote: false, text: "pourquoi ?" },
      { quote: true, text: "c" },
      { quote: false, text: "et" },
    ]);
    // Without a quote, a message is as typed, blank lines included.
    for (const text of ["\n a >b \n", ">>> print(1)", ">= 3", "```\n> sortie\n```"]) {
      expect(splitQuotes(text)).toEqual([{ quote: false, text }]);
    }
  });

  it(`takes ${MAX_QUOTES} quotes at most`, () => {
    const quotes = new DraftQuotes();
    for (let index = 0; index <= MAX_QUOTES; index += 1) quotes.add(`q${index}`);
    expect(quotes.items).toHaveLength(MAX_QUOTES);
    expect(quotes.notice).toBe("8 citations au plus par message.");
    quotes.remove(quotes.items[0]!.key);
    expect(quotes.notice).toBeUndefined();
  });
});
