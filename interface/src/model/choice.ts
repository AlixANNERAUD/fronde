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

export const DEFAULT_MODEL = "Modèle par défaut";

/** The provider and model of a conversation, by name when the server offers them. */
export function agentLabel(providers: ProviderChoice[], summary: ThreadSummary): string {
  const provider = providers.find((offered) => offered.id === summary.provider);
  const model =
    summary.model === undefined
      ? DEFAULT_MODEL.toLowerCase()
      : (provider?.models.find((offered) => offered.id === summary.model)?.name ?? summary.model);
  return `${provider?.name ?? summary.provider} · ${model}`;
}
