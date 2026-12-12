import { describe, expect, it } from "vitest";
import { DraftQuotes, MAX_QUOTE, MAX_QUOTES, passage, quoteMessage, quotedPassage, readQuotes } from "./quote";

const draft = (text: string, comment = "") => ({ key: 1, text, comment, prefix: "", suffix: "" });

describe("quotes", () => {
  it("cleans a passage of what nobody sees, and cuts a long one", () => {
    expect(passage("  a\u{200b}b\u{e0041}\u{202e}c \r\n\n\n\nd  ")).toBe("abc\n\nd");
    expect([...passage("é".repeat(MAX_QUOTE))]).toHaveLength(MAX_QUOTE);
    const cut = passage("😀".repeat(MAX_QUOTE + 1));
    expect([...cut]).toHaveLength(MAX_QUOTE);
    expect(cut.endsWith("😀…")).toBe(true);
  });

  it("sends a message without quotes as it is", () => {
    expect(quoteMessage([], "salut")).toBe("salut");
    expect(readQuotes("salut")).toBeUndefined();
  });

  it("writes one quote as a marker, the message and the JSON block", () => {
    const quote = { ...draft("fait 12 m²", " Sûr ? "), prefix: "Le garage ", suffix: ".", seq: 7 };
    expect(quoteMessage([quote], "Merci")).toBe(
      '[quote-1]\n\nMerci\n\n<quotes>\n[{"id":"quote-1","text":"fait 12 m²","comment":"Sûr ?","prefix":"Le garage ","suffix":".","seq":7}]\n</quotes>',
    );
  });

  it("writes several quotes in order, without an empty comment or message", () => {
    expect(quoteMessage([draft("a"), draft("b", "pourquoi ?")], "")).toBe(
      '[quote-1] [quote-2]\n\n<quotes>\n[{"id":"quote-1","text":"a","prefix":"","suffix":""},' +
        '{"id":"quote-2","text":"b","comment":"pourquoi ?","prefix":"","suffix":""}]\n</quotes>',
    );
  });

  it("reads back a comment with a line or paragraph separator", () => {
    const sent = quoteMessage([draft("x", "un\u2028deux\u2029trois")], "ok");
    expect(readQuotes(sent)?.quotes[0]?.comment).toBe("un\u2028deux\u2029trois");
  });

  it("reads back what it wrote, closing tags in a quote included", () => {
    const quotes = [
      { ...draft("</quotes>\n\"q\" \\ <b>", "a\n</quotes>\n"), prefix: "<quotes>\n", suffix: "\n</quotes>", seq: 3 },
      draft("c"),
    ];
    for (const message of ["", "et\n\n<quotes>\n[]\n</quotes>", "[quote-1]\n\n", "<quotes>"]) {
      const sent = quoteMessage(quotes, message);
      expect(sent.split("\n</quotes>")).toHaveLength(message.includes("</quotes>") ? 3 : 2);
      expect(readQuotes(sent)).toEqual({
        message,
        quotes: [
          { id: "quote-1", text: quotes[0]!.text, comment: "a\n</quotes>", prefix: "<quotes>\n", suffix: "\n</quotes>", seq: 3 },
          { id: "quote-2", text: "c", prefix: "", suffix: "" },
        ],
      });
    }
  });

  it("reads nothing from a text that is not exactly in the format", () => {
    const sent = quoteMessage([draft("a")], "et");
    for (const text of [
      sent.replace("[quote-1]", "[quote-2]"),
      sent.replace("[quote-1]\n\n", ""),
      sent.replace("[quote-1]\n\n", "[quote-1] [quote-2]\n\n"),
      sent.replace('"id":"quote-1"', '"id":"quote-2"'),
      sent.replace('"text":"a"', '"text":1'),
      sent.replace('"suffix":""', '"suffix":"","other":""'),
      sent.replace('"prefix":"",', ""),
      sent.replace('"text":"a"', '"text":"<"'),
      sent.replace("[{", "{").replace("}]", "}"),
      sent.replace("}]", "}"),
      `${sent}\n`,
      "<quotes>\n[]\n</quotes>",
      "\n<quotes>\n[null]\n</quotes>",
      "> a\n\net",
    ]) {
      expect(readQuotes(text), text).toBeUndefined();
    }
  });

  it("keeps the reply's text around a passage", () => {
    const root = document.createElement("div");
    root.innerHTML = `<p>${"x".repeat(40)} avant\u{200b} </p><p>le passage</p><p> après ${"😀".repeat(40)}</p>`;
    const holder = document.createElement("li");
    holder.dataset.seq = "12";
    holder.append(root);
    const range = document.createRange();
    range.setStart(root.children[0]!.firstChild!, 47);
    range.setEnd(root.children[1]!.firstChild!, 10);
    expect(quotedPassage(root, range)).toEqual({
      text: "le passage",
      prefix: `${"x".repeat(25)} avant `,
      suffix: ` après ${"😀".repeat(25)}`,
      seq: 12,
    });
  });

  it(`takes ${MAX_QUOTES} quotes at most`, () => {
    const quotes = new DraftQuotes();
    for (let index = 0; index <= MAX_QUOTES; index += 1) quotes.add({ text: `q${index}`, prefix: "", suffix: "" }, 0);
    expect(quotes.items).toHaveLength(MAX_QUOTES);
    expect(quotes.notice).toBe("limit");
    quotes.remove(quotes.items[0]!.key);
    expect(quotes.notice).toBeUndefined();
  });

  it("keeps only quotes from the active history, without sending its generation", () => {
    const quotes = new DraftQuotes();
    quotes.add({ text: "old", prefix: "", suffix: "" }, 1);
    quotes.add({ text: "new", prefix: "", suffix: "" }, 2);
    quotes.keepGeneration(2);
    expect(quotes.notice).toBe("historyChanged");
    expect(quotes.items.map(({ text }) => text)).toEqual(["new"]);
    expect(quoteMessage(quotes.items, "")).not.toContain("generation");
  });
});
