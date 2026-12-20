import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { ModelPicker } from "./ModelPicker";

const PROVIDERS: ProviderChoice[] = [
  { id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] },
  { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }, { id: "opus", name: "Opus" }] },
];

const select = (name: string) => screen.getByRole("combobox", { name }) as HTMLSelectElement;

function Picker({ onChange, providers = PROVIDERS }: { onChange: (choice: Choice) => void; providers?: ProviderChoice[] }) {
  const [choice, setChoice] = useState<Choice>({});
  return (
    <ModelPicker
      providers={providers}
      choice={choice}
      disabled={false}
      onChange={(next) => {
        setChoice(next);
        onChange(next);
      }}
    />
  );
}

function popoverSupport() {
  const show = vi.fn(function (this: HTMLElement) { this.style.display = "block"; });
  const hide = vi.fn(function (this: HTMLElement) { this.style.display = "none"; });
  Object.defineProperties(HTMLElement.prototype, {
    showPopover: { value: show, configurable: true },
    hidePopover: { value: hide, configurable: true },
  });
  return {
    show,
    restore() {
      Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
      Reflect.deleteProperty(HTMLElement.prototype, "hidePopover");
    },
  };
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
  const { show, restore } = popoverSupport();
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
    restore();
  }
});

it.each([
  { field: "an accent-insensitive name", query: "nebuleuse", id: "nova-id", name: "Nébuleuse" },
  { field: "a case-insensitive ID", query: "NOVA-ID", id: "nova-id", name: "Nébuleuse" },
  { field: "a padded name", query: " nebuleuse ", id: "nova-id", name: "\u00a0Nébuleuse \t" },
  { field: "a padded ID", query: "NOVA-ID", id: "\u00a0nova-id \t", name: "Nébuleuse" },
])("accepts $field before a partial match and passes the original ID", async ({ query, id, name }) => {
  const user = userEvent.setup();
  const changed = vi.fn();
  const { restore } = popoverSupport();
  try {
    render(<Picker onChange={changed} providers={[
      { id: "atlas", name: "Atlas", models: [{ id: "nova-id-plus", name: "Nébuleuse Plus" }] },
      { id: "orion", name: "Orion", models: [{ id, name }] },
    ]} />);
    const trigger = screen.getByRole("button", { name: "Modèle" });
    await user.click(trigger);
    await user.type(screen.getByRole("searchbox"), query);
    const exact = screen.getByRole("option", { name: /^Nébuleuse\s*Orion$/ });
    const partial = screen.getByRole("option", { name: /^Nébuleuse Plus\s*Atlas$/ });
    const results = screen.getAllByRole("option");
    expect(changed).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "orion", model: id });
    expect(results).toEqual([exact, partial]);
    expect(document.activeElement).toBe(trigger);
  } finally {
    restore();
  }
});

describe("a live catalogue update in the searchable menu", () => {
  const namesake = (id: string, name: string): ProviderChoice => ({ id, name, models: [{ id: "shared", name: "Twin" }] });
  const atlas = namesake("atlas", "Atlas");
  const orion = namesake("orion", "Orion");
  const lyra = namesake("lyra", "Lyra");
  let restore: () => void;
  beforeEach(() => { restore = popoverSupport().restore; });
  afterEach(() => restore());

  async function open() {
    const user = userEvent.setup();
    const changed = vi.fn();
    const picker = (providers: ProviderChoice[]) => <Picker providers={providers} onChange={changed} />;
    const view = render(picker([atlas, orion]));
    const trigger = screen.getByRole("button", { name: "Modèle" });
    await user.click(trigger);
    const search = screen.getByRole("searchbox") as HTMLInputElement;
    const reachOrion = async () => {
      await user.type(search, "twin");
      await user.keyboard("{ArrowDown}{ArrowDown}");
      expect(document.activeElement).toBe(screen.getByRole("option", { name: /^Twin\s*Orion$/ }));
    };
    return { user, changed, trigger, search, reachOrion, refresh: (providers: ProviderChoice[]) => view.rerender(picker(providers)) };
  }

  it.each([
    ["another provider appears", [lyra, atlas, orion]],
    ["the results reorder", [orion, atlas]],
    ["only its provider remains", [orion]],
  ] as const)("keeps Enter on the model reached with the arrows when %s", async (_, next) => {
    const { user, changed, trigger, reachOrion, refresh } = await open();
    await reachOrion();
    refresh([...next]);
    expect(changed).not.toHaveBeenCalled();
    await user.keyboard("{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "orion", model: "shared" });
    expect(document.activeElement).toBe(trigger);
  });

  it("waits for a fresh arrow choice instead of accepting a namesake after its provider disappears", async () => {
    const { user, changed, search, reachOrion, refresh } = await open();
    await reachOrion();
    refresh([atlas]);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    expect(search.value).toBe("twin");
    await user.keyboard("{ArrowDown}{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "atlas", model: "shared" });
  });

  it("keeps navigation inside the menu when the focused provider button is removed", async () => {
    const { user, changed, refresh } = await open();
    await user.tab();
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Orion" }));
    refresh([atlas]);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    await user.keyboard("{ArrowUp}{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "atlas", model: "shared" });
  });

  it.each(["", "tw"])("does not reinterpret the search %j after the browsed provider disappears", async (query) => {
    const { user, changed, search, refresh } = await open();
    await user.click(screen.getByRole("button", { name: "Orion" }));
    if (query) await user.type(search, query);
    refresh([atlas]);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    await user.type(search, query ? "in{Enter}" : "twin{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "atlas", model: "shared" });
  });

  it.each(["same count", "one remaining", "original returns"])("does not replace the first search match on refresh (%s)", async (scenario) => {
    const { user, changed, search, refresh } = await open();
    const absent = { ...atlas, models: [] };
    refresh([absent, orion]);
    await user.type(search, "twin");
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(screen.getByRole("option").textContent).toContain("Orion");
    refresh(scenario === "one remaining" ? [atlas] : [atlas, { ...orion, models: [] }]);
    if (scenario === "original returns") refresh([absent, orion]);
    expect(document.activeElement).toBe(search);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    // Even an edit that normalizes to the same query is a fresh choice.
    await user.type(search, " {Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: scenario === "original returns" ? "orion" : "atlas", model: "shared" });
  });

  it("keeps Enter available when an unrelated refresh leaves the first raw pair unchanged", async () => {
    const { user, changed, search, refresh } = await open();
    await user.type(search, "twin");
    refresh([atlas, lyra]);
    await user.keyboard("{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "atlas", model: "shared" });
  });

  it("does not rearm the same search match when the browsed provider disappears and returns", async () => {
    const { user, changed, search, refresh } = await open();
    const other = { ...orion, models: [] };
    refresh([atlas, other]);
    await user.click(screen.getByRole("button", { name: "Orion" }));
    await user.type(search, "twin");
    refresh([atlas]);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    refresh([atlas, other]);
    await user.keyboard("{Enter}");
    expect(changed).not.toHaveBeenCalled();
    await user.keyboard("{ArrowDown}{Enter}");
    expect(changed).toHaveBeenCalledExactlyOnceWith({ provider: "atlas", model: "shared" });
  });
});
