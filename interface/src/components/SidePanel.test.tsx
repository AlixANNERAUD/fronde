import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SidePanel } from "./SidePanel";

const close = vi.fn();

function TwoTabs() {
  const [active, setActive] = useState("one");
  const tabs = [
    { id: "one", label: "Un", content: <p>Premier</p> },
    { id: "two", label: "Deux", content: <p>Second</p> },
  ];
  return <SidePanel tabs={tabs} active={active} onSelect={setActive} onClose={close} />;
}

describe("side panel", () => {
  afterEach(() => localStorage.clear());

  it("shows one tab at a time and closes", async () => {
    render(<TwoTabs />);
    expect(screen.getByRole("tabpanel", { name: "Un" }).textContent).toBe("Premier");
    await userEvent.click(screen.getByRole("tab", { name: "Deux" }));
    expect(screen.getByRole("tabpanel", { name: "Deux" }).textContent).toBe("Second");
    expect(screen.queryByText("Premier")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Fermer le panneau" }));
    expect(close).toHaveBeenCalled();
  });

  it("remembers the width that the keys give it", async () => {
    const first = render(<TwoTabs />);
    screen.getByRole("separator", { name: "Largeur du panneau" }).focus();
    await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
    const width = screen.getByRole("separator").getAttribute("aria-valuenow");
    expect(Number(width)).toBeGreaterThanOrEqual(320);
    first.unmount();
    render(<TwoTabs />);
    expect(screen.getByRole("separator").getAttribute("aria-valuenow")).toBe(width);
    expect(screen.getByRole("complementary").style.getPropertyValue("--panel-width")).toBe(`${width}px`);
  });
});
