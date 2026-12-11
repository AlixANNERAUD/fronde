// Above the message box of a new conversation: its provider, then its model.

import { chosen, DEFAULT_MODEL, type Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { Select } from "./primitives";

type Props = {
  /** What the node offers, the default provider first. */
  providers: ProviderChoice[];
  /** What the owner picked. */
  choice: Choice;
  disabled: boolean;
  onChange: (choice: Choice) => void;
};

export function ModelPicker({ providers, choice, disabled, onChange }: Props) {
  const shown = chosen(providers, choice);
  const models = providers.find((provider) => provider.id === shown.provider)?.models ?? [];
  return (
    <div className="mx-auto mb-2 flex w-full max-w-3xl min-w-0 flex-wrap gap-2">
      <Select
        aria-label="Fournisseur"
        className="w-auto max-w-full"
        value={shown.provider}
        disabled={disabled}
        // Another provider starts on its default model.
        onChange={(event) => onChange({ provider: event.target.value })}
      >
        {providers.map((provider) => (
          <option key={provider.id} value={provider.id}>
            {provider.name}
          </option>
        ))}
      </Select>
      <Select
        aria-label="Modèle"
        className="w-auto max-w-full"
        value={shown.model ?? ""}
        disabled={disabled}
        onChange={(event) =>
          onChange({ provider: shown.provider, model: event.target.value || undefined })
        }
      >
        <option value="">{DEFAULT_MODEL}</option>
        {models.map((model) => (
          <option key={model.id} value={model.id}>
            {model.name}
          </option>
        ))}
      </Select>
    </div>
  );
}
