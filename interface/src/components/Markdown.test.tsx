import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import ReactMarkdown from "react-markdown";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Item } from "../model/chat";
import { mayHaveMath } from "../model/markdown";
import { quotable, rangeText } from "../model/quote";
import type { Send } from "../page";
import { Markdown } from "./Markdown";
import { RowView } from "./Rows";

// The real renderer, counting how often a text is parsed.
vi.mock("react-markdown", async (original) => {
  const actual = await original<typeof import("react-markdown")>();
  return { ...actual, default: vi.fn(actual.default) };
});

const send: Send = () => true;

const message = (...lines: string[]) => render(<Markdown text={lines.join("\n")} />).container;

describe("Markdown of an agent", () => {
  afterEach(() => vi.mocked(ReactMarkdown).mockClear());

  it("renders the elements of GitHub-flavoured Markdown", () => {
    const container = message(
      "# Titre",
      "",
      "Un *accent*, un **fort**, du ~~barré~~ et `du code`.",
      "",
      "- [x] fait",
      "- [ ] à faire",
      "",
      "1. premier",
      "",
      "> cité",
      "",
      "| Poste | Montant |",
      "| --- | ---: |",
      "| Courses | 12 € |",
      "",
      "---",
    );
    expect(screen.getByRole("heading", { level: 1, name: "Titre" })).toBeTruthy();
    for (const tag of ["em", "strong", "del", "code", "ul", "ol", "blockquote", "hr"]) {
      expect(container.querySelector(tag), tag).toBeTruthy();
    }
    const boxes = screen.getAllByRole<HTMLInputElement>("checkbox");
    expect(boxes.map((box) => [box.checked, box.disabled])).toEqual([
      [true, true],
      [false, true],
    ]);
    const table = screen.getByRole("table");
    expect(table.parentElement?.className).toBe("markdown-table");
    expect(within(table).getByRole("cell", { name: "12 €" })).toBeTruthy();
  });

  it("drops raw HTML", () => {
    const container = message("<img src=x onerror=alert(1)>", "", "<script>alert(1)</script>", "", "a <b>b</b> c");
    expect(container.querySelector("img, script, b")).toBeNull();
    expect(container.textContent).not.toContain("alert");
  });

  it("shows unsafe link targets as text", () => {
    const container = message(
      "[un](javascript:alert(1)) [deux](data:text/html,x) [trois](/auth/sign-out) [quatre][r]",
      "",
      "[r]: file:///etc/passwd",
    );
    expect(container.querySelector("a")).toBeNull();
    expect(container.textContent?.trim()).toBe("un deux trois quatre");
  });

  it("opens a link apart and says where it leads", () => {
    const container = message("[https://bank.example](https://evil.example/x) puis https://example.test/a");
    const [hidden, bare] = screen.getAllByRole("link");
    expect(hidden?.getAttribute("href")).toBe("https://evil.example/x");
    expect(hidden?.getAttribute("title")).toBe("https://evil.example/x");
    expect(hidden?.getAttribute("target")).toBe("_blank");
    expect(hidden?.getAttribute("rel")).toBe("noopener noreferrer");
    expect(container.textContent).toContain("https://bank.example (evil.example) puis");
    expect(bare?.textContent).toBe("https://example.test/a");
    expect(container.textContent).not.toContain("(example.test)");
  });

  it("never loads an image of a chat message", () => {
    const container = message(
      "![Graphique](https://example.test/chart.png?secret=1)",
      "",
      "[![badge](https://track.example/b.png)](https://example.test/page)",
      "",
      "![local](data:image/png;base64,AAAA)",
    );
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("a a")).toBeNull();
    const image = screen.getByRole("link", { name: "Image : Graphique" });
    expect(image.getAttribute("href")).toBe("https://example.test/chart.png?secret=1");
    expect(container.textContent).toContain("Image : Graphique (example.test)");
    expect(screen.getByRole("link", { name: "Image : badge" }).getAttribute("href")).toBe("https://example.test/page");
    expect(container.textContent).toContain("local");
  });

  it("copies a code block and says so", async () => {
    // `setup` installs a clipboard.
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText");
    message("```rust", "fn main() {", "    println!(\"<b>\");", "}", "```");
    expect(screen.getByText("rust")).toBeTruthy();
    const button = screen.getByRole("button", { name: "Copier le code rust" });
    button.focus();
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledWith("fn main() {\n    println!(\"<b>\");\n}");
    expect(button.textContent).toBe("Copié");
    expect(screen.getByText("Code copié")).toBeTruthy();
    await waitFor(() => expect(button.textContent).toBe("Copier"), { timeout: 5_000 });
  });

  it("says when the code cannot be copied", async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("denied"));
    message("```", "x", "```");
    await user.click(screen.getByRole("button", { name: "Copier le code" }));
    expect(screen.getByText("Impossible de copier le code")).toBeTruthy();
  });

  it("colours a language it knows, and keeps the code as it is", async () => {
    const container = message("```ts", "const a: string = \"<img src=x>\";", "```");
    await waitFor(() => expect(container.querySelector(".hljs-keyword")?.textContent).toBe("const"));
    expect(container.querySelector("pre")?.textContent).toBe("const a: string = \"<img src=x>\";");
    expect(container.querySelector("img")).toBeNull();
  });

  it("renders a message that is still arriving", () => {
    const text = "Voici :\n\n| a | b |\n| - | - |\n| 1 |\n\n```py\nprint(1)\n";
    const { container, rerender } = render(<Markdown text="" />);
    for (let end = 1; end <= text.length; end += 1) rerender(<Markdown text={text.slice(0, end)} />);
    expect(container.querySelector("pre")?.textContent).toBe("print(1)");
    expect(screen.getByRole("table")).toBeTruthy();
  });

  it("parses only the message that changed", () => {
    const first: Item = { kind: "assistant", text: "Un" };
    const rows = (last: string, open: boolean) =>
      [first, { kind: "assistant", text: last } as const].map((item, index) => (
        <RowView key={index} item={item} open={open} send={send} />
      ));
    const { rerender } = render(<>{rows("De", true)}</>);
    expect(ReactMarkdown).toHaveBeenCalledTimes(2);
    rerender(<>{rows("Deux", false)}</>);
    expect(ReactMarkdown).toHaveBeenCalledTimes(3);
  });

  it("keeps the owner's message plain, and formats one that an agent wrote", () => {
    const owner = render(<RowView item={{ kind: "user", text: "**a**", by: undefined }} open send={send} />);
    expect(owner.container.querySelector("strong")).toBeNull();
    expect(owner.container.textContent).toBe("**a**");
    owner.unmount();
    const parent = render(<RowView item={{ kind: "user", text: "**a**", by: "Budget" }} open send={send} />);
    expect(parent.container.querySelector("strong")?.textContent).toBe("a");
  });
});

describe("math in an agent's Markdown", () => {
  /** Rendered once KaTeX has arrived. */
  async function formulas(...lines: string[]) {
    const container = message(...lines);
    // KaTeX arrives through a dynamic import, slow when every test file runs at once.
    await waitFor(() => expect(container.querySelector(".katex, .katex-error")).toBeTruthy(), { timeout: 10_000 });
    return container;
  }

  const sources = (container: HTMLElement) =>
    Array.from(container.querySelectorAll("annotation"), (annotation) => annotation.textContent?.trim());

  it("leaves prices and shell variables as text", () => {
    for (const text of [
      "Ça coûte $5 et $10.",
      "De $5/$10 à ($20-$30).",
      "Ajoute $HOME/bin:$PATH.",
      "Un seul $ ne fait rien, ni 5$ et 10$.",
    ]) {
      const { container } = render(<Markdown text={text} />);
      expect(container.textContent?.trim()).toBe(text);
      expect(mayHaveMath(text), text).toBe(false);
    }
  });

  it("renders inline and displayed formulas", async () => {
    const container = await formulas(
      "Soit $x^2$ et $$y$$ ici.",
      "",
      "$$",
      "\\int_0^1 f",
      "$$",
      "",
      "$$e=mc^2$$",
      "",
      "```math",
      "a+b",
      "```",
    );
    expect(sources(container)).toEqual(["x^2", "y", "\\int_0^1 f", "e=mc^2", "a+b"]);
    expect(container.querySelectorAll(".katex-display")).toHaveLength(3);
  });

  it("keeps prices and code beside a formula", async () => {
    const container = await formulas("Pour $5, mets $HOME puis `echo $PATH` : $n$ fois, soit $10.");
    expect(sources(container)).toEqual(["n"]);
    expect(container.querySelector("code")?.textContent).toBe("echo $PATH");
    expect(container.textContent).toContain("Pour $5, mets $HOME puis");
    expect(container.textContent).toContain("soit $10.");
  });

  it("makes no link, image or HTML of a formula", async () => {
    const container = await formulas(
      "$\\href{javascript:alert(1)}{x}$ $\\url{https://evil.example}$ $\\includegraphics{https://evil.example/a.png}$",
      "",
      "$\\htmlData{x=1}{y}$",
    );
    expect(container.querySelector("a, img, [data-x]")).toBeNull();
  });

  it("shows a malformed or hostile formula as its source", async () => {
    const container = await formulas("$\\frac{1}{$", "", "$\\def\\a{\\a\\a}\\a$");
    const errors = Array.from(container.querySelectorAll(".katex-error"), (error) => error.textContent);
    expect(errors).toEqual(["\\frac{1}{", "\\def\\a{\\a\\a}\\a"]);
  });

  it("shows a formula still arriving as its source", async () => {
    const view = render(<Markdown text={"Voici $$\n\\frac{1}"} />);
    view.rerender(<Markdown text={"Voici :\n\n$$\n\\frac{1}{"} />);
    await waitFor(() => expect(view.container.querySelector(".markdown-code")).toBeTruthy(), { timeout: 10_000 });
    expect(view.container.querySelector(".markdown-code code")?.textContent).toBe("$$\n\\frac{1}{");
    expect(view.container.querySelector(".katex, .katex-error")).toBeNull();
    view.rerender(<Markdown text={"Voici :\n\n$$\n\\frac{1}{2}\n$$"} />);
    expect(view.container.querySelector(".katex-display")).toBeTruthy();
    view.rerender(<Markdown text={"Soit $\\frac{1}{"} />);
    expect(view.container.textContent).toContain("Soit $\\frac{1}{");
  });

  it("quotes a formula as its source, whole", async () => {
    const container = await formulas("Soit $x^2$ ici.");
    const range = document.createRange();
    const letter = container.querySelector(".katex-html .mord")!.firstChild!;
    range.setStart(container.querySelector("p")!.firstChild!, 0);
    range.setEnd(letter, 1);
    container.firstElementChild!.setAttribute("data-quotable", "");
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    const found = quotable(selection)!;
    expect(rangeText(found.range)).toBe("Soit $x^2$");
    selection.removeAllRanges();
  });

  it("quotes a displayed formula with its double dollars", async () => {
    const container = await formulas("Avant", "", "$$", "\\int_0^1 f", "$$");
    const range = document.createRange();
    const symbol = container.querySelector(".katex-display .katex-html .mop")!.firstChild!;
    range.setStart(symbol, 0);
    range.setEnd(symbol, 1);
    container.firstElementChild!.setAttribute("data-quotable", "");
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    const found = quotable(selection)!;
    expect(rangeText(found.range)).toBe("$$\\int_0^1 f$$");
    selection.removeAllRanges();
  });
});
