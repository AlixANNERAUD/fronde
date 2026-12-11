import { render, screen } from "@testing-library/react";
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

describe("side panel", () => {
  afterEach(() => localStorage.clear());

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

  it("remembers the width that the keys give it", async () => {
    const first = render(<Viewers />);
    screen.getByRole("separator", { name: "Largeur du panneau" }).focus();
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
    const width = screen.getByRole("separator").getAttribute("aria-valuenow");
    expect(Number(width)).toBeGreaterThanOrEqual(320);
    first.unmount();
    render(<Viewers />);
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe(width);
    expect(screen.getByRole("dialog").style.getPropertyValue("--panel-width")).toBe(`${width}px`);
  });
});
