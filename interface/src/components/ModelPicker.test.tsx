import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { ModelPicker } from "./ModelPicker";

const PROVIDERS: ProviderChoice[] = [
  { id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] },
  { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }, { id: "opus", name: "Opus" }] },
];

const select = (name: string) => screen.getByRole("combobox", { name }) as HTMLSelectElement;

function Picker({ onChange }: { onChange: (choice: Choice) => void }) {
  const [choice, setChoice] = useState<Choice>({});
  return (
    <ModelPicker
      providers={PROVIDERS}
      choice={choice}
      disabled={false}
      onChange={(next) => {
        setChoice(next);
        onChange(next);
      }}
    />
  );
}

describe("the picker of a new conversation", () => {
  it("preselects the default, then offers the models of the provider picked", async () => {
    const user = userEvent.setup();
    const changed = vi.fn();
    render(<Picker onChange={changed} />);
    expect(select("Fournisseur").value).toBe("claude");
    expect(select("Modèle").value).toBe("");

    await user.selectOptions(select("Modèle"), "Opus");
    expect(changed).toHaveBeenLastCalledWith({ provider: "claude", model: "opus" });

    await user.selectOptions(select("Fournisseur"), "Codex");
    expect(changed).toHaveBeenLastCalledWith({ provider: "codex" });
    expect(select("Modèle").value).toBe("");
    expect([...select("Modèle").options].map((option) => option.text)).toEqual(["Modèle par défaut", "Sol", "Opus"]);

    await user.selectOptions(select("Modèle"), "Sol");
    await user.selectOptions(select("Modèle"), "Modèle par défaut");
    expect(changed).toHaveBeenLastCalledWith({ provider: "codex", model: undefined });
  });
});

it("opens an anchored model menu without changing provider until an option is chosen", async () => {
  const user = userEvent.setup();
  const changed = vi.fn();
  const show = vi.fn(function (this: HTMLElement) { this.style.display = "block"; });
  const hide = vi.fn(function (this: HTMLElement) { this.style.display = "none"; });
  Object.defineProperties(HTMLElement.prototype, {
    showPopover: { value: show, configurable: true },
    hidePopover: { value: hide, configurable: true },
  });
  try {
    render(<Picker onChange={changed} />);
    const trigger = screen.getByRole("button", { name: "Modèle" });
    await user.click(trigger);
    expect(show).toHaveBeenCalledOnce();
    expect(screen.getByRole("searchbox", { name: "Rechercher un modèle" })).toBe(document.activeElement);
    expect(trigger.textContent).toContain("Claude");
    const search = screen.getByRole("searchbox", { name: "Rechercher un modèle" });
    await user.type(search, "Sol");
    expect(screen.getByRole("option", { name: /Sol.*Codex/ })).toBeDefined();
    expect(changed).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(changed).toHaveBeenLastCalledWith({ provider: "codex", model: "sol" });
    expect(trigger.textContent).toContain("Codex");
    expect(trigger.getAttribute("aria-description")).toContain("Codex");
    changed.mockClear();
    await user.click(trigger);
    await user.click(screen.getByRole("option", { name: "Modèle par défaut" }));
    expect(trigger.textContent).toContain("Codex");
    expect(trigger.textContent).toContain("Modèle par défaut");
    changed.mockClear();
    await user.click(trigger);
    await user.type(screen.getByRole("searchbox"), "Opus");
    expect(screen.getAllByRole("option")).toHaveLength(2);
    await user.click(screen.getByRole("option", { name: /Opus.*Claude/ }));
    expect(changed).toHaveBeenLastCalledWith({ provider: "claude", model: "opus" });
    changed.mockClear();
    await user.click(trigger);
    await user.click(screen.getByRole("button", { name: "Codex" }));
    expect(changed).not.toHaveBeenCalled();
    await user.click(screen.getByRole("option", { name: "Sol" }));
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "codex", model: "sol" });
    expect(trigger.textContent).toContain("Sol");
    expect(document.activeElement).toBe(trigger);
    await user.click(trigger);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(changed).toHaveBeenCalledTimes(1);
  } finally {
    Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
    Reflect.deleteProperty(HTMLElement.prototype, "hidePopover");
  }
});
