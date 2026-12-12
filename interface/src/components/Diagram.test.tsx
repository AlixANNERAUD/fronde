import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LanguageProvider } from "../Language";
import { Markdown } from "./Markdown";
import { RowView } from "./Rows";

const fence = (code: string, language = "mermaid") => ["```" + language, code, "```"].join("\n");
const flow = "flowchart LR\n  A[Entrée] --> B[Sortie]";
const sequence = "sequenceDiagram\n  Client->>Nœud: Bonjour";
const preview = () => screen.getByRole("button", { name: "Afficher le diagramme" });

describe("diagrams in agent Markdown", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    localStorage.clear();
  });

  it("only offers diagrams on explicit Mermaid fences, not owner messages or ordinary code", () => {
    const { container } = render(
      <>
        <RowView item={{ kind: "user", text: fence(flow), by: undefined }} open send={() => true} />
        <Markdown text={[fence(flow, "text"), fence(flow, ""), fence(flow), fence(sequence, "Mermaid")].join("\n\n")} />
        <Markdown text={fence("graph TD; A --> B")} base="notes" />
      </>,
    );
    expect(screen.getAllByRole("button", { name: "Afficher le diagramme" })).toHaveLength(3);
    expect(container.querySelectorAll("pre")).toHaveLength(5);
    expect(document.querySelector("iframe, img")).toBeNull();
  });

  it.each([
    "pie\n  \"Local\" : 1",
    "---\ntitle: Report\n---\n" + flow,
    "flowchart LR\n%%{init: {}}%%\nA --> B",
    flow + "\nclick A",
    flow + "\nstyle A fill:blue",
    flow + "\nA@{ shape: rect }",
    flow + "\nA & B --> C",
    flow + "\nC[<b>Label</b>]",
    sequence + "\nlinks Client: {}",
    "flowchart LR\n" + "A".repeat(4096),
    "flowchart LR\n" + "A --> B\n".repeat(65),
    "sequenceDiagram\n" + "participant A\n".repeat(81),
  ])("leaves unsupported or excessive input as source (#%#)", (source) => {
    const { container } = render(<Markdown text={fence(source)} />);
    expect(screen.getByText("Source uniquement")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Afficher le diagramme" })).toBeNull();
    expect(container.querySelector("code")?.textContent).toBe(source);
    expect(screen.getByRole("button", { name: "Copier le code mermaid" })).toBeTruthy();
  });

  it("switches languages and still copies literal source", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText");
    render(<LanguageProvider><Markdown text={fence(sequence)} /></LanguageProvider>);
    expect(screen.getByRole("button", { name: "Show diagram" })).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Copy mermaid code" }));
    expect(write).toHaveBeenCalledWith(sequence);
  });

  it("cancels the private preview when a streamed fence changes", async () => {
    const user = userEvent.setup();
    const view = render(<Markdown text={fence(flow)} />);
    preview().focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(document.querySelector("iframe")).not.toBeNull(), { timeout: 5000 });
    const frame = document.querySelector("iframe")!;
    expect(frame.getAttribute("sandbox")).toBe("allow-scripts");
    expect(frame.srcdoc).not.toContain("Entrée");
    view.rerender(<Markdown text={fence(sequence)} />);
    expect(document.querySelector("iframe, img")).toBeNull();
    expect(preview()).toBeTruthy();
    expect(view.container.querySelector("code")?.textContent).toBe(sequence);
  });

  it("only accepts the current private port, enlarges a small preview and keeps its source", async () => {
    // jsdom cannot run the sandbox. Supply the same 16 x 8 PNG over a window event and
    // over the private port. No window event (including those of other frames) may win.
    const picture = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAICAIAAAB/FOjAAAAAEUlEQVR4nGP4TyJgGNVACw0A7KR+kCdLKfUAAAAASUVORK5CYII=";
    const channel = new MessageChannel();
    vi.stubGlobal("MessageChannel", class { port1 = channel.port1; port2 = channel.port2; });
    const user = userEvent.setup();
    const write = vi.spyOn(navigator.clipboard, "writeText");
    const { container } = render(<Markdown text={fence(flow)} />);
    await user.click(preview());
    await waitFor(() => expect(document.querySelector("iframe")).not.toBeNull(), { timeout: 5000 });
    window.dispatchEvent(new MessageEvent("message", { data: picture }));
    expect(container.querySelector("img")).toBeNull();
    channel.port2.postMessage(picture);
    const image = await screen.findByRole("img");
    expect(image.getAttribute("width")).toBe("8");
    expect(document.querySelector("iframe, svg")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Agrandir le diagramme" }));
    expect(image.getAttribute("width")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Copier le code mermaid" }));
    expect(write).toHaveBeenCalledWith(flow);
    await user.click(screen.getByRole("button", { name: "Afficher le code source" }));
    expect(container.querySelector("code")?.textContent).toBe(flow);
  });

  it.each(["not an image", "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg", "data:image/png;base64," + "A".repeat(4_194_304)])(
    "keeps the source on an invalid reply (#%#)",
    async (data) => {
      const channel = new MessageChannel();
      vi.stubGlobal("MessageChannel", class { port1 = channel.port1; port2 = channel.port2; });
      const { container } = render(<Markdown text={fence(flow)} />);
      await userEvent.click(preview());
      channel.port2.postMessage(data);
      expect(await screen.findByText("Aperçu indisponible.")).toBeTruthy();
      expect(container.querySelector("code")?.textContent).toBe(flow);
      expect(document.querySelector("iframe, img")).toBeNull();
    },
  );

  it("returns to the copyable source on timeout", async () => {
    const view = render(<Markdown text={fence(flow)} />);
    vi.useFakeTimers();
    try {
      await act(async () => preview().click());
      await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
      const status = screen.getByRole("status");
      expect(status.textContent).toBe("Aperçu indisponible.");
      expect(status.closest("button")).toBeNull();
      expect(view.container.querySelector("code")?.textContent).toBe(flow);
      expect(document.querySelector("iframe, img")).toBeNull();
      await act(async () => screen.getByRole("button", { name: "Réessayer" }).click());
      expect(status.textContent).toBe("Chargement…");
      await act(async () => screen.getByRole("button", { name: "Annuler" }).click());
      expect(status.textContent).toBe("");
      expect(preview()).toBeTruthy();
    } finally {
      vi.useRealTimers();
    }
  });
});
