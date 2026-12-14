// The provider and the model of a new conversation, and what a conversation says it runs on.

import type { ProviderChoice, ThreadSummary } from "../protocol/generated";

/** What the owner picked for a new conversation; an absent field is the default. */
export type Choice = { provider?: string; model?: string };

/**
 * What the picker shows and `create` sends: `pick` while the server still offers it, else the
 * default provider, the first one, with its agent's default model. Empty while the server has
 * offered nothing: the node then uses its defaults.
 */
export function chosen(providers: ProviderChoice[], pick: Choice): Choice {
  const provider = providers.find((offered) => offered.id === pick.provider) ?? providers[0];
  if (!provider) return {};
  const model = provider.models.find((offered) => offered.id === pick.model)?.id;
  return model === undefined ? { provider: provider.id } : { provider: provider.id, model };
}

/** Display names, not selections. An omitted model need not be the first one offered. */
type AgentLabel = { provider: string; model?: string };

export function agentLabel(providers: ProviderChoice[], summary: Pick<ThreadSummary, "provider" | "model">): AgentLabel {
  const provider = providers.find((offered) => offered.id === summary.provider);
  const name = provider?.name ?? summary.provider;
  if (summary.model === undefined) return { provider: name };
  const model = provider?.models.find((offered) => offered.id === summary.model);
  return { provider: name, model: model?.name ?? summary.model };
}

/** Only the local default label is translated, never a provider's name or model id. */
export function formatAgent({ provider, model }: AgentLabel, defaultModel?: string): string {
  const shown = model ?? defaultModel?.toLowerCase();
  return shown ? `${provider} · ${shown}` : provider;
}
