import { useCallback, useId, useLayoutEffect, useRef, useState } from "react";
import { useLanguage } from "../Language";
import type { Choice } from "../model/choice";
import type { ProviderChoice } from "../protocol/generated";
import { Button } from "./primitives";
import "./composer-model-menu.css";

export const supportsModelMenu = () => typeof HTMLElement !== "undefined" &&
  typeof HTMLElement.prototype.showPopover === "function";

type Filter = { group?: string; query: string };
const optionKey = (source: ProviderChoice, id: string) => JSON.stringify([source.id, id]);

type Props = {
  providers: ProviderChoice[];
  value: Choice;
  defaultLabel: string;
  disabled?: boolean;
  hint?: string;
  onChange: (choice: Choice) => void;
};

/** The provider column is navigation; picking a model is the only commit. */
export function ComposerModelMenu({ providers, value, defaultLabel, disabled, hint, onChange }: Props) {
  const { t, language } = useLanguage();
  const id = useId();
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState<Filter>({ query: "" });
  const { group, query } = filter;
  const searchChoice = useRef<{ filter: Filter; key?: string } | undefined>(undefined);
  const anchor = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const active = providers.find(({ id }) => id === value.provider);
  const provider = providers.find(({ id }) => id === group) ?? active ?? providers[0];
  const groupAvailable = group === undefined || provider?.id === group;
  const multiple = providers.length > 1;
  const currentLabel = active?.models.find(({ id }) => id === value.model)?.name ?? defaultLabel;
  const providerName = multiple ? active?.name : undefined;
  const selectionLabel = providerName ? `${providerName}: ${currentLabel}` : currentLabel;
  const normalize = (text: string) => text.toLocaleLowerCase(language).normalize("NFD").replace(/\p{Diacritic}/gu, "");
  const needle = normalize(query.trim());
  // Ignore padding only for comparison; keep the original ID for a later send.
  const exactMatch = (text: string) => normalize(text.trim()) === needle;
  const acrossProviders = Boolean(needle) && multiple;
  const groups = acrossProviders ? providers : provider ? [provider] : [];
  const choices = groups.flatMap((source) => [{ id: "", name: defaultLabel }, ...source.models]
    .filter(({ id, name }) => normalize(`${name} ${id}${acrossProviders ? ` ${source.name}` : ""}`).includes(needle))
    .map((item) => ({ ...item, source, exact: exactMatch(item.id) || exactMatch(item.name) })));
  // Enter in the search box picks the first result, even if its provider is listed later.
  if (needle) choices.sort((a, b) => Number(b.exact) - Number(a.exact));
  const first = choices[0];
  const firstKey = groupAvailable && first ? optionKey(first.source, first.id) : undefined;
  // Only an explicit edit, provider click or reopen can arm a different first search result.
  useLayoutEffect(() => {
    if (!open) return;
    if (searchChoice.current?.filter !== filter) searchChoice.current = { filter, key: firstKey };
    else if (searchChoice.current.key !== firstKey) searchChoice.current.key = undefined;
  }, [open, filter, firstKey]);
  const findLabel = language === "fr" ? "Rechercher un modèle" : "Search models";
  const hide = (focus: boolean) => {
    setOpen(false);
    if (popup.current?.matches(":popover-open")) popup.current.hidePopover();
    if (focus) anchor.current?.focus({ preventScroll: true });
  };
  const pick = (source: ProviderChoice, model: string) => {
    if (disabled || (model && !source.models.some(({ id }) => id === model))) return;
    onChange({ provider: source.id, model: model || undefined });
    hide(true);
  };
  const items = () => [...(popup.current?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [])];

  // The keyed button owns the keyboard choice. If it vanishes, Enter must not pick a namesake.
  const rowRef = useCallback((row: HTMLButtonElement | null) => {
    if (row) return () => {
      if (document.activeElement === row) popup.current?.focus({ preventScroll: true });
    };
  }, []);

  // A catalogue update can resize the open menu without starting a new keyboard interaction.
  useLayoutEffect(() => {
    const el = popup.current;
    if (!open || !el) return;
    const closed = (event: Event) => {
      if ((event as ToggleEvent).newState === "closed") setOpen(false);
    };
    el.addEventListener("toggle", closed);
    el.showPopover();
    const touch = typeof matchMedia !== "undefined" && matchMedia("(pointer: coarse)").matches;
    (touch ? el : search.current)?.focus({ preventScroll: true });
    return () => {
      el.removeEventListener("toggle", closed);
      if (el.matches(":popover-open")) el.hidePopover();
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open || !popup.current || !anchor.current) return;
    const el = popup.current;
    const trigger = anchor.current;
    const position = () => {
      const limit = window.visualViewport;
      const offsetX = limit?.offsetLeft ?? 0;
      const offsetY = limit?.offsetTop ?? 0;
      const width = limit?.width ?? window.innerWidth;
      const height = limit?.height ?? window.innerHeight;
      const rect = trigger.getBoundingClientRect();
      const shownWidth = Math.min(width - 16, multiple ? 420 : 304);
      el.style.width = `${shownWidth}px`;
      el.style.left = `${Math.max(offsetX + 8, Math.min(rect.right - shownWidth, offsetX + width - shownWidth - 8))}px`;
      const above = Math.max(0, rect.top - offsetY - 12);
      const below = Math.max(0, offsetY + height - rect.bottom - 12);
      const placeAbove = above >= below;
      el.style.maxHeight = `${Math.min(384, placeAbove ? above : below)}px`;
      el.style.top = `${placeAbove ? rect.top - el.getBoundingClientRect().height - 6 : rect.bottom + 6}px`;
    };
    const controller = new AbortController();
    position();
    window.addEventListener("resize", position, { signal: controller.signal });
    window.visualViewport?.addEventListener("resize", position, { signal: controller.signal });
    window.visualViewport?.addEventListener("scroll", position, { signal: controller.signal });
    const resize = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(position);
    resize?.observe(el);
    return () => {
      controller.abort();
      resize?.disconnect();
    };
  }, [open, multiple]);

  return (
    <>
      <Button ref={anchor} size="small" variant="ghost" className="composer-model-trigger min-w-0 max-w-full shrink"
        aria-label={t.model} aria-description={hint ? `${selectionLabel}. ${hint}` : selectionLabel} aria-haspopup="dialog" aria-expanded={open}
        aria-controls={open ? id : undefined} disabled={disabled || !providers.length}
        onKeyDown={(event) => { if (event.key === "Enter" && event.repeat) event.preventDefault(); }}
        onClick={() => {
          if (open) hide(true);
          else { setFilter({ group: value.provider, query: "" }); setOpen(true); }
        }}>
        <span className="truncate">{selectionLabel}</span>
        <svg aria-hidden="true" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5"><path d="m4 6 4 4 4-4" /></svg>
      </Button>
      {open && (
        <div ref={popup} id={id} popover="auto" role="dialog" tabIndex={-1} aria-label={t.model}
          className="composer-model-menu"
          onBlur={(event) => {
            if (event.relatedTarget instanceof Node && event.relatedTarget !== anchor.current &&
              !event.currentTarget.contains(event.relatedTarget)) hide(false);
          }}
          onKeyDown={(event) => {
            if (event.nativeEvent.isComposing) return;
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              hide(true);
              return;
            }
            const options = items();
            if (!options.length) return;
            const index = options.findIndex((option) => option === document.activeElement);
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              if (index < 0 && document.activeElement !== search.current && document.activeElement !== popup.current) return;
              event.preventDefault();
              const next = index < 0 ? (event.key === "ArrowDown" ? 0 : options.length - 1)
                : (index + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
              options[next]?.focus();
            } else if (event.key === "Enter" && document.activeElement === search.current) {
              event.preventDefault();
              if (!event.repeat && firstKey !== undefined && searchChoice.current?.key === firstKey) options[0]?.click();
            } else if (event.key === "Enter" && event.repeat) event.preventDefault();
          }}>
          <input ref={search} type="search" aria-label={findLabel} aria-controls={`${id}-choices`}
            aria-description={language === "fr" ? "Parcourir les modèles avec les flèches." : "Browse models with the arrow keys."}
            placeholder={findLabel} value={query} onChange={(event) => setFilter({ group: provider?.id, query: event.target.value })} />
          <div className="composer-model-menu-body" data-has-providers={multiple || undefined}>
            {multiple && <div className="composer-model-providers" role="group" aria-label={t.provider}>
              {providers.map((item) => <button key={item.id} ref={rowRef} type="button" aria-pressed={provider?.id === item.id}
                onClick={() => {
                  setFilter({ group: item.id, query: "" });
                  if (typeof matchMedia === "undefined" || !matchMedia("(pointer: coarse)").matches) {
                    search.current?.focus({ preventScroll: true });
                  }
                }}>
                {item.name}
              </button>)}
            </div>}
            <div id={`${id}-choices`} className="composer-model-options" role="listbox" aria-label={t.model}>
              {choices.map((item) => <button key={optionKey(item.source, item.id)} ref={rowRef} type="button" role="option" tabIndex={-1}
                aria-selected={value.provider === item.source.id && (value.model ?? "") === item.id}
                onClick={() => pick(item.source, item.id)}>{item.name}{acrossProviders && <small className="block text-muted-foreground">{item.source.name}</small>}</button>)}
              {!choices.length && <span role="status">{language === "fr" ? "Aucun modèle" : "No models"}</span>}
            </div>
          </div>
        </div>
      )}
    </>
  );
}
