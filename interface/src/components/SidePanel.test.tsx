import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SidePanel } from "./SidePanel";

const close = vi.fn();

function Viewers() {
  const [active, setActive] = useState("one");
  const tabs = [
    { id: "one", label: "Un", content: <p>Premier</p> },
    { id: "two", label: "Deux", content: <p>Second</p> },
    { id: "three", label: "Trois", content: <p>Troisième</p> },
  ];
  return <SidePanel tabs={tabs} active={active} onSelect={setActive} onClose={close} />;
}

function viewport(width: number) {
  vi.stubGlobal("innerWidth", width);
  fireEvent(window, new Event("resize"));
}

describe("side panel", () => {
  afterEach(() => {
    localStorage.clear();
    vi.unstubAllGlobals();
  });

  it("shows one tab at a time and closes", async () => {
    render(<Viewers />);
    expect(screen.getByRole("tabpanel", { name: "Un" }).textContent).toBe("Premier");
    await userEvent.click(screen.getByRole("tab", { name: "Deux" }));
    expect(screen.getByRole("tabpanel", { name: "Deux" }).textContent).toBe("Second");
    expect(screen.queryByText("Premier")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Fermer le panneau" }));
    expect(close).toHaveBeenCalled();
  });

  it("moves through the tab strip without opening a different viewer until activation", async () => {
    const keyboard = userEvent.setup();
    render(<Viewers />);
    const tab = (name: string) => screen.getByRole("tab", { name });
    expect(document.activeElement).toBe(tab("Un"));
    await keyboard.keyboard("{ArrowLeft}");
    expect(document.activeElement).toBe(tab("Trois"));
    expect(tab("Un").getAttribute("aria-selected")).toBe("true");
    expect(screen.queryByText("Troisième")).toBeNull();
    await keyboard.keyboard("{Home}{ArrowRight}");
    expect(document.activeElement).toBe(tab("Deux"));
    await keyboard.keyboard("{End}");
    expect(document.activeElement).toBe(tab("Trois"));
    await keyboard.keyboard("{ArrowRight}");
    expect(document.activeElement).toBe(tab("Un"));
    await keyboard.keyboard("{ArrowRight}{Enter}");
    const panel = screen.getByRole("tabpanel", { name: "Deux" });
    expect(panel.textContent).toBe("Second");
    expect(tab("Deux").getAttribute("aria-controls")).toBe(panel.id);
    expect(tab("Un").getAttribute("aria-controls")).not.toBe(panel.id);
    await keyboard.keyboard("{ArrowRight} ");
    expect(screen.getByRole("tabpanel", { name: "Trois" }).textContent).toBe("Troisième");
    expect(tab("Deux").tabIndex).toBe(-1);
    await keyboard.keyboard("{ArrowLeft}{Tab}");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Fermer le panneau" }));
    await keyboard.tab({ shift: true });
    expect(document.activeElement).toBe(tab("Trois"));
  });

  it("leaves Escape to the viewer when it handled that key", async () => {
    close.mockClear();
    render(<SidePanel
      tabs={[{ id: "one", label: "Un", content: <input aria-label="Recherche interne" onKeyDown={(event) => {
        if (event.key === "Escape") event.preventDefault();
      }} /> }]}
      active="one"
      onSelect={() => undefined}
      onClose={close}
    />);
    screen.getByRole("textbox", { name: "Recherche interne" }).focus();
    await userEvent.keyboard("{Escape}");
    expect(close).not.toHaveBeenCalled();
  });

  it("uses the reference width and caps it to leave room for the center", () => {
    viewport(1440);
    render(<Viewers />);
    const handle = screen.getByRole("separator", { name: "Largeur du panneau" });
    const dialog = screen.getByRole("dialog");
    expect(handle.getAttribute("aria-controls")).toBe(dialog.id);
    for (const [screenWidth, width] of [[1440, 540], [1920, 540], [1024, 540], [981, 540]] as const) {
      viewport(screenWidth);
      expect(handle.getAttribute("aria-valuenow")).toBe(String(width));
      expect(handle.getAttribute("aria-valuetext")).toBe(`${width} px`);
      expect(dialog.style.getPropertyValue("--panel-width")).toBe(`${width}px`);
    }
    expect(localStorage.getItem("fronde.panel.width")).toBeNull();
  });

  it("keeps a saved width across smaller windows and resizes from the visible edge", async () => {
    viewport(1440);
    localStorage.setItem("fronde.panel.width", "700");
    render(<Viewers />);
    const handle = screen.getByRole("separator");
    handle.focus();
    viewport(1024);
    expect(handle.getAttribute("aria-valuemax")).toBe("664");
    expect(handle.getAttribute("aria-valuenow")).toBe("664");
    await userEvent.keyboard("{ArrowLeft}");
    expect(localStorage.getItem("fronde.panel.width")).toBe("700");
    viewport(1440);
    expect(handle.getAttribute("aria-valuenow")).toBe("700");
    viewport(1024);
    await userEvent.keyboard("{ArrowRight}");
    expect(handle.getAttribute("aria-valuenow")).toBe("632");
    expect(localStorage.getItem("fronde.panel.width")).toBe("632");
    expect(document.activeElement).toBe(handle);
  });

  it("respects the announced limits and leaves modified shortcuts alone", async () => {
    viewport(1440);
    localStorage.setItem("fronde.panel.width", "Infinity");
    render(<Viewers />);
    const handle = screen.getByRole("separator");
    handle.focus();
    expect(handle.getAttribute("aria-valuenow")).toBe("540");
    expect(handle.getAttribute("aria-valuemin")).toBe("360");
    expect(handle.getAttribute("aria-valuemax")).toBe("1007");
    await userEvent.keyboard("{Home}{ArrowRight}");
    expect(handle.getAttribute("aria-valuenow")).toBe("360");
    await userEvent.keyboard("{End}{ArrowLeft}");
    expect(handle.getAttribute("aria-valuenow")).toBe("1007");
    await userEvent.keyboard("{Shift>}{ArrowRight}{/Shift}{Control>}{Home}{/Control}");
    expect(handle.getAttribute("aria-valuenow")).toBe("1007");
  });

  it("reads the row next to the conversation rail, not the whole viewport", () => {
    viewport(1024);
    render(<div className="workspace-frame"><aside className="workspace-sidebar" /><div className="chat-page" /><Viewers /></div>);
    const box = (width: number) => ({ width }) as DOMRect;
    vi.spyOn(document.querySelector(".workspace-frame")!, "getBoundingClientRect").mockImplementation(() => box(1024));
    vi.spyOn(document.querySelector(".workspace-sidebar")!, "getBoundingClientRect").mockImplementation(() => box(256));
    viewport(1025);
    expect(screen.getByRole("separator").getAttribute("aria-valuemax")).toBe("408");
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe("408");
  });

  it("returns to the opener when the mobile layout hides the focused handle", async () => {
    const media = Object.assign(new EventTarget(), { matches: false });
    vi.stubGlobal("matchMedia", () => media);
    render(<button>Ouvrir</button>);
    const opener = screen.getByRole("button");
    opener.focus();
    render(<Viewers />);
    const handle = screen.getByRole("separator");
    handle.focus();
    // The browser blurs the hidden separator before the resize event.
    handle.blur();
    media.matches = true;
    viewport(390);
    expect(screen.getByRole("dialog").getAttribute("aria-modal")).toBe("true");
    expect(document.activeElement).toBe(screen.getByRole("tab", { name: "Un" }));
    await userEvent.keyboard("{Escape}");
    expect(document.activeElement).toBe(opener);
  });

  it("accepts an exact width without dragging and cancels an edit without closing the panel", async () => {
    viewport(1440);
    const keyboard = userEvent.setup();
    render(<Viewers />);
    const handle = screen.getByRole("separator");
    fireEvent.click(handle);
    const field = screen.getByRole("spinbutton", { name: /Largeur du panneau/ });
    expect(document.activeElement).toBe(field);
    await keyboard.clear(field);
    await keyboard.keyboard("1009{Enter}");
    expect(localStorage.getItem("fronde.panel.width")).toBeNull();
    await keyboard.clear(field);
    await keyboard.keyboard("485");
    await keyboard.click(screen.getByRole("button", { name: "OK" }));
    expect(handle.getAttribute("aria-valuenow")).toBe("485");
    expect(document.activeElement).toBe(handle);
    await keyboard.keyboard("{Enter}");
    expect(document.activeElement).toBe(screen.getByRole("spinbutton"));
    await keyboard.keyboard("621{Escape}");
    expect(screen.queryByRole("spinbutton")).toBeNull();
    expect(localStorage.getItem("fronde.panel.width")).toBe("485");
    expect(document.activeElement).toBe(handle);
  });

  it("keeps a valid draft on resize and otherwise shows the visible width", () => {
    viewport(1440);
    render(<Viewers />);
    fireEvent.click(screen.getByRole("separator"));
    const field = screen.getByRole<HTMLInputElement>("spinbutton");
    expect(field.value).toBe("540");
    viewport(1024);
    expect(field.max).toBe("664");
    expect(field.value).toBe("540");
    viewport(1440);
    expect(field.value).toBe("540");
    fireEvent.change(field, { target: { value: "371" } });
    viewport(1024);
    expect(field.value).toBe("371");
    viewport(1440);
    fireEvent.change(field, { target: { value: "690" } });
    viewport(1024);
    expect(field.value).toBe("540");
    expect(document.activeElement).toBe(field);
    expect(localStorage.getItem("fronde.panel.width")).toBeNull();
  });

  it("remembers the width that the keys give it", async () => {
    const first = render(<Viewers />);
    screen.getByRole("separator", { name: "Largeur du panneau" }).focus();
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
    const width = screen.getByRole("separator").getAttribute("aria-valuenow");
    expect(Number(width)).toBeGreaterThanOrEqual(360);
    first.unmount();
    render(<Viewers />);
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe(width);
    expect(screen.getByRole("dialog").style.getPropertyValue("--panel-width")).toBe(`${width}px`);
  });
});
