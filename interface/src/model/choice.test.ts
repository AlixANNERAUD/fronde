import { describe, expect, it } from "vitest";
import type { ProviderChoice } from "../protocol/generated";
import { summary } from "../test-messages";
import { agentLabel, chosen } from "./choice";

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
    const thread = (provider: string, model?: string) => summary(2, "Vols", "10:00", { provider, model });
    expect(agentLabel(PROVIDERS, thread("claude", "opus"))).toBe("Claude · Opus");
    expect(agentLabel(PROVIDERS, thread("codex"))).toBe("Codex · modèle par défaut");
    // A provider or a model the node no longer offers shows by its id.
    expect(agentLabel(PROVIDERS, thread("agy", "gemini"))).toBe("agy · gemini");
  });
});
