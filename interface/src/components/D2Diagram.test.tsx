import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LanguageProvider } from "../Language";
import { Markdown } from "./Markdown";
import { RowView } from "./Rows";

const fence = (code: string, language = "d2") => ["~~~" + language, code, "~~~"].join("\n");
const pair = "Central -> Paris\nCentral -> Rouen";
const branches = (count: number) => Array.from({ length: count }, (_, i) => "Central -> Node_" + (i + 1)).join("\n");
const preview = () => screen.getByRole("button", { name: "Aperçu D2" });

describe("simple D2 diagrams", () => {
  afterEach(() => {
    localStorage.clear();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("only offers explicit D2 fences in agent Markdown and files, never plain owner text", () => {
    const { container } = render(
      <>
        <RowView item={{ kind: "user", text: fence(pair), by: undefined }} open send={() => true} />
        <RowView item={{ kind: "assistant", text: fence(pair) }} open send={() => true} simple />
        <Markdown text={fence(pair, "D2")} base="notes" />
        <Markdown text={fence(pair, "text")} />
      </>,
    );
    expect(screen.getAllByRole("button", { name: "Aperçu D2" })).toHaveLength(2);
    expect(container.querySelectorAll("pre")).toHaveLength(3);
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("keeps the original source for copy and draws only local text on demand", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText");
    vi.stubGlobal("fetch", vi.fn());
    const code = "  Central -> Nœud_2\n\nCentral->Nœud_1";
    const { container } = render(<LanguageProvider><Markdown text={fence(code)} base="" /></LanguageProvider>);
    const button = screen.getByRole("button", { name: "D2 preview" });
    expect(container.querySelector("code")?.textContent).toBe(code);
    button.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Show source code" })).toBe(button);
    expect(document.activeElement).toBe(button);
    const list = screen.getByRole("list", { name: "Destinations from Central" });
    expect(within(list).getAllByRole("listitem").map(item => item.textContent)).toEqual(["Nœud_2", "Nœud_1"]);
    expect(container.querySelector("iframe, svg, img, a, script, canvas, pre")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Copy d2 code" }));
    await user.keyboard("{Enter}");
    expect(write).toHaveBeenCalledWith(code);
    await user.tab({ shift: true });
    await user.keyboard(" ");
    expect(document.activeElement).toBe(button);
    expect(container.querySelector("code")?.textContent).toBe(code);
    expect(screen.queryByRole("list")).toBeNull();
  });

  it("makes all 16 destinations reachable in one tab stop without trapping Tab", async () => {
    const user = userEvent.setup();
    render(<><Markdown text={fence(branches(16))} /><button>Next</button></>);
    preview().focus();
    await user.keyboard("{Enter}{Tab}{Tab}");
    const list = screen.getByRole("list", { name: "Destinations depuis Central" });
    const leaves = within(list).getAllByRole("listitem");
    expect(leaves).toHaveLength(16);
    expect(document.activeElement).toBe(leaves[0]);
    await user.keyboard("{ArrowDown}");
    expect(document.activeElement).toBe(leaves[1]);
    await user.keyboard("{End}");
    expect(document.activeElement).toBe(leaves[15]);
    await user.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(leaves[14]);
    await user.keyboard("{Home}");
    expect(document.activeElement).toBe(leaves[0]);
    await user.keyboard("{End}{Tab}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Next" }));
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(leaves[15]);
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Copier le code d2" }));
  });

  it("invalidates only a changed source, with no unsolicited reveal or focus on a new chunk", async () => {
    const user = userEvent.setup();
    const scroll = vi.fn();
    const original = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scroll;
    try {
      const view = render(<Markdown text={fence(pair)} />);
      expect(scroll).not.toHaveBeenCalled();
      await user.click(preview());
      expect(scroll).toHaveBeenCalledTimes(1);
      const list = screen.getByRole("list");
      scroll.mockClear();
      view.rerender(<Markdown text={fence(pair) + "\n\nA following paragraph"} />);
      expect(screen.getByRole("list")).toBe(list);
      expect(scroll).not.toHaveBeenCalled();
      view.rerender(<Markdown text={fence(branches(3))} />);
      expect(screen.queryByRole("list")).toBeNull();
      expect(view.container.querySelector("code")?.textContent).toBe(branches(3));
      expect(document.activeElement).not.toBe(preview());
      expect(scroll).not.toHaveBeenCalled();
    } finally {
      HTMLElement.prototype.scrollIntoView = original;
    }
  });

  it.each([
    "Central -> Paris",
    branches(17),
    pair + "\nParis -> Lyon",
    pair + "\nCentral -> paris",
    pair + "\nCentral -> CENTRAL",
    pair + "\nCentral -> other -> Else",
    pair + "\nCentral -> <img src=x>",
    pair + "\nCentral -> https://example.test",
    pair + "\nCentral -> @import",
    pair + "\nCentral -> $(run)",
    pair + "\nCentral -> \u202eNode",
    pair + "\nCentral -> Shape",
    pair + "\nCentral -> " + "A".repeat(33),
    pair + "\n" + " ".repeat(4096),
  ])("falls back to the entire copyable source (#%#)", (code) => {
    const { container } = render(<Markdown text={fence(code)} />);
    expect(screen.queryByRole("button", { name: "Aperçu D2" })).toBeNull();
    expect(screen.getByRole("button", { name: "Copier le code d2" })).toBeTruthy();
    expect(container.querySelector("code")?.textContent).toBe(code);
    expect(container.querySelector("iframe, img, a, svg, script")).toBeNull();
  });
});
