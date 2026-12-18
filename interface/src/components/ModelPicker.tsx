// The composer chooses a provider only at creation. A later choice stays on that provider.

import { useLanguage } from "../Language";
import { chosen, type Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { cn, Select } from "./primitives";
import { ComposerModelMenu, supportsModelMenu } from "./ComposerModelMenu";

// Forced colors suppress the ring's box shadow. Keep an outline for keyboard focus there.
const CONTROL =
  "w-auto max-w-full truncate border-transparent px-1 text-muted-foreground shadow-none hover:bg-accent hover:text-foreground focus-visible:outline-hidden focus-visible:ring-muted-foreground dark:bg-transparent";

type Props = {
  /** What the node offers, the default provider first. */
  providers: ProviderChoice[];
  /** What the owner picked. */
  choice: Choice;
  disabled: boolean;
  onChange: (choice: Choice) => void;
};

export function ModelPicker({ providers, choice, disabled, onChange }: Props) {
  const { t } = useLanguage();
  const shown = chosen(providers, choice);
  if (supportsModelMenu()) return <ComposerModelMenu providers={providers} value={shown}
    defaultLabel={t.composerDefaultModel} disabled={disabled} onChange={onChange} />;
  const models = providers.find((provider) => provider.id === shown.provider)?.models ?? [];
  return (
    <div className="flex min-w-0 items-center gap-1">
      <Select
        aria-label={t.provider}
        className={cn(CONTROL, "min-w-20")}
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
        aria-label={t.model}
        className={CONTROL}
        value={shown.model ?? ""}
        disabled={disabled}
        onChange={(event) =>
          onChange({ provider: shown.provider, model: event.target.value || undefined })
        }
      >
        <option value="">{t.composerDefaultModel}</option>
        {models.map((model) => (
          <option key={model.id} value={model.id}>
            {model.name}
          </option>
        ))}
      </Select>
    </div>
  );
}

type ThreadModelProps = {
  provider: ProviderChoice;
  current?: string;
  draft?: string;
  onChange: (choice?: string) => void;
};

export function ThreadModelPicker({ provider, current, draft, onChange }: ThreadModelProps) {
  const { t } = useLanguage();
  const name = provider.models.find((model) => model.id === current)?.name;
  const follow = current === undefined ? t.composerDefaultModel : name ? t.currentModel(name) : t.unavailableModel(current);
  const hint = t.nextModelHint(provider.name);
  if (supportsModelMenu()) return <ComposerModelMenu providers={[provider]}
    value={{ provider: provider.id, model: draft }} defaultLabel={follow} hint={hint}
    onChange={({ model }) => onChange(model)} />;
  return (
    <Select
      aria-label={t.model}
      aria-description={hint}
      title={hint}
      className={cn(CONTROL, draft && "bg-accent text-accent-foreground dark:bg-accent")}
      value={draft ?? ""}
      onChange={(event) => onChange(event.target.value || undefined)}
    >
      <option value="">{follow}</option>
      {provider.models.map((model) => (
        <option key={model.id} value={model.id}>{model.name}</option>
      ))}
    </Select>
  );
}
