import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { ModelPicker } from "./ModelPicker";

const PROVIDERS: ProviderChoice[] = [
  { id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] },
  { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }] },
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
    expect([...select("Modèle").options].map((option) => option.text)).toEqual(["Modèle par défaut", "Sol"]);

    await user.selectOptions(select("Modèle"), "Sol");
    await user.selectOptions(select("Modèle"), "Modèle par défaut");
    expect(changed).toHaveBeenLastCalledWith({ provider: "codex", model: undefined });
  });
});
