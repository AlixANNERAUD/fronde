import { describe, expect, it } from "vitest";
import type { ProviderChoice } from "../protocol/generated";
import { summary } from "../test-messages";
import { agentLabel, chosen, formatAgent } from "./choice";

const PROVIDERS: ProviderChoice[] = [
  { id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] },
  { id: "codex", name: "Codex", models: [] },
];

describe("the choice of a new conversation", () => {
  it("is the default provider with its default model until the owner picks", () => {
    expect(chosen(PROVIDERS, {})).toEqual({ provider: "claude" });
  });

  it("keeps what the owner picked while it is offered", () => {
    expect(chosen(PROVIDERS, { provider: "claude", model: "opus" })).toEqual({
      provider: "claude",
      model: "opus",
    });
    expect(chosen(PROVIDERS, { provider: "codex" })).toEqual({ provider: "codex" });
  });

  it("drops what the node no longer offers", () => {
    expect(chosen(PROVIDERS, { provider: "agy", model: "opus" })).toEqual({
      provider: "claude",
      model: "opus",
    });
    expect(chosen(PROVIDERS, { provider: "codex", model: "opus" })).toEqual({ provider: "codex" });
  });

  it("sends nothing while the node offers nothing", () => {
    expect(chosen([], { provider: "codex" })).toEqual({});
  });

  it("names a conversation's provider and model", () => {
    const names = (provider: string, model?: string) =>
      agentLabel(PROVIDERS, summary(2, "Vols", "10:00", { provider, model }));
    expect(formatAgent(names("claude", "opus"), "Default model")).toBe("Claude · Opus");
    expect(formatAgent(names("codex"), "Modèle par défaut")).toBe("Codex · modèle par défaut");
    expect(formatAgent(names("claude"))).toBe("Claude");
    // A provider or a model the node no longer offers shows by its id.
    expect(formatAgent(names("agy", "gemini"))).toBe("agy · gemini");
    expect(formatAgent(names("claude", "UNKNOWN"), "Default model")).toBe("Claude · UNKNOWN");
  });
});
