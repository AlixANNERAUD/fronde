import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Gear, KeyRound, UserRound, X } from "../components/icons";
import { PlaceLink } from "../components/PlaceLink";
import { useLanguage } from "../Language";
import { hrefOf, navigate, type Place } from "../router";
import type { ThreadId } from "../protocol/generated";
import type { SectionName } from "./useNodeSettings";
import "./settings-surface.css";

type Props = {
  thread: ThreadId;
  section: SectionName | "usage";
  sidebar?: boolean;
  returnPlace?: Place;
  onDismiss?: () => void;
  children: ReactNode;
};

type SearchHit = { view: Props["section"]; label: string; Icon: typeof UserRound; target?: string };
const hitKey = ({ target, view }: SearchHit) => target ?? view;

/** The workspace owns the route. The dialog owns focus and blocks background interaction. */
export function SettingsFrame({ thread, section, returnPlace, onDismiss, children }: Props) {
  const { t, language } = useLanguage();
  const usage = section === "usage";
  const destination = returnPlace ?? { view: "thread", id: thread };
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const pressedBackdrop = useRef(false);
  const search = useRef<HTMLInputElement>(null);
  const searchButton = useRef<HTMLButtonElement>(null);
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState<string>();
  const [searchOpen, setSearchOpen] = useState(false);
  const [jump, setJump] = useState<{ view: Props["section"]; id: string }>();
  const searchLabel = language === "fr" ? "Rechercher dans les réglages" : "Search settings";
  const close = onDismiss ?? (() => navigate(destination, true));
  const links = [
    { view: "settings", label: t.profile, Icon: UserRound },
    { view: "connections", label: t.connections, Icon: KeyRound },
    { view: "administration", label: t.administration, Icon: Gear },
  ] as const;
  const title = usage ? t.usageLimits : section === "settings" ? t.profile : t[section];
  const normalize = (value: string) => value.toLocaleLowerCase(language)
    .normalize("NFD").replace(/\p{Diacritic}/gu, "");
  const needle = normalize(query.trim());
  const options: readonly SearchHit[] = [
    ...links,
    { view: "usage", label: t.usageLimits, Icon: UserRound },
    { view: "connections", label: t.accounts, Icon: KeyRound, target: "subscription-accounts" },
    { view: "connections", label: t.services, Icon: KeyRound, target: "services" },
    { view: "connections", label: t.machines, Icon: KeyRound, target: "machines" },
    { view: "settings", label: t.preferences, Icon: UserRound, target: "preferences" },
    { view: "settings", label: t.schedules, Icon: UserRound, target: "schedules" },
  ];
  const matches = (term: string): readonly SearchHit[] => term
    ? options.filter(({ label }) => normalize(label).includes(term)) : links;
  const visibleLinks = matches(needle);
  // A translation can reorder matches under a stationary mouse; entering a row is not a new choice.
  const active = visibleLinks.findIndex((hit) => hitKey(hit) === cursor);
  const choose = (view: Props["section"], target?: string) => {
    setJump(target ? { view, id: target } : undefined);
    if (searchOpen || query) {
      heading.current?.focus();
      setSearchOpen(false);
      setQuery("");
      setCursor(undefined);
    }
  };

  const dismissSearch = () => {
    const nav = search.current?.closest(".settings-surface-nav");
    if (!nav?.contains(document.activeElement)) return false;
    if (query) {
      setQuery("");
      setCursor(undefined);
      search.current?.focus();
      return true;
    }
    if (!searchOpen) return false;
    setSearchOpen(false);
    searchButton.current?.focus();
    return true;
  };

  useLayoutEffect(() => {
    const popup = dialog.current;
    if (!popup) return;
    if (typeof popup.showModal === "function") popup.showModal();
    else popup.open = true;
    heading.current?.focus();
    return () => {
      if (typeof popup.close === "function") popup.close();
    };
  }, []);
  useLayoutEffect(() => {
    if (searchOpen) search.current?.focus();
  }, [searchOpen]);
  useLayoutEffect(() => {
    if (usage) heading.current?.focus();
  }, [usage]);

  useLayoutEffect(() => {
    const popup = dialog.current;
    const waiting = heading.current;
    if (!popup || !jump) return;
    if (jump.view !== section || !waiting || document.activeElement !== waiting) {
      setJump(undefined);
      return;
    }
    const find = () => {
      if (document.activeElement !== waiting) return true;
      const match = document.getElementById(jump.id);
      if (!match || !popup.contains(match)) return false;
      match.focus();
      match.scrollIntoView?.({ block: "nearest" });
      return true;
    };
    if (find()) {
      setJump(undefined);
      return;
    }

    // A group can arrive after the node read. Leaving the heading abandons this jump.
    const dispose = () => {
      observer.disconnect();
      document.removeEventListener("focusin", onFocus);
    };
    const finish = () => {
      dispose();
      setJump(undefined);
    };
    const observer = new MutationObserver(() => {
      if (find()) finish();
    });
    const onFocus = ({ target }: FocusEvent) => {
      if (target !== waiting) finish();
    };
    document.addEventListener("focusin", onFocus);
    observer.observe(popup, { childList: true, subtree: true });
    return dispose;
  }, [jump, section]);

  return (
    <dialog
      ref={dialog}
      aria-label={usage ? title : t.settings}
      className="settings-surface"
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing) return;
        if (event.key === "Escape" && (event.repeat || dismissSearch())) {
          event.preventDefault();
          return;
        }
        if (usage || event.altKey) return;
        const field = event.target instanceof HTMLElement && event.target.closest("input, textarea, select, [contenteditable]");
        const slash = event.key === "/" && !event.metaKey && !event.ctrlKey && !field;
        const find = event.key.toLowerCase() === "f" && !event.shiftKey && (event.metaKey || event.ctrlKey);
        if (!slash && !find) return;
        event.preventDefault();
        if (matchMedia("(width < 48rem)").matches) setSearchOpen(true);
        else search.current?.focus();
      }}
      onCancel={(event) => {
        event.preventDefault();
        if (!dismissSearch()) close();
      }}
      onPointerDown={(event) => {
        pressedBackdrop.current = event.target === event.currentTarget;
      }}
      onPointerUp={(event) => {
        if (event.target !== event.currentTarget) pressedBackdrop.current = false;
      }}
      onClick={(event) => {
        if (pressedBackdrop.current && event.target === event.currentTarget) close();
        pressedBackdrop.current = false;
      }}
    >
      <div className="settings-surface-grid" data-usage={usage || undefined}>
        {!usage && (
          <nav aria-label={t.settings} className="settings-surface-nav" data-search-open={searchOpen || undefined}
            onBlur={(event) => {
              if (searchOpen && !event.currentTarget.contains(event.relatedTarget)) {
                setQuery("");
                setSearchOpen(false);
              }
            }}
            onMouseDown={(event) => {
              if (searchOpen && event.target !== search.current) event.preventDefault();
            }}>
            <div className="settings-surface-search">
              <svg className="settings-surface-search-glyph" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                <circle cx="11" cy="11" r="6" /><path d="m16 16 4 4" />
              </svg>
              <button
                type="button"
                ref={searchButton}
                className="settings-surface-search-toggle"
                aria-label={searchLabel}
                aria-expanded={searchOpen}
                onClick={() => {
                  if (searchOpen) setQuery("");
                  setSearchOpen(!searchOpen);
                }}
              >
                <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
                  <circle cx="11" cy="11" r="6" /><path d="m16 16 4 4" />
                </svg>
              </button>
              <input ref={search} type="search" value={query} role="combobox" aria-label={searchLabel}
                aria-autocomplete="list" aria-expanded={!!needle && visibleLinks.length > 0}
                aria-controls={needle ? "settings-results" : undefined}
                aria-activedescendant={needle && active >= 0 ? `settings-hit-${cursor}` : undefined}
                placeholder={language === "fr" ? "Rechercher" : "Search"}
                onChange={(event) => {
                  const value = event.target.value;
                  const first = matches(normalize(value.trim()))[0];
                  setCursor(first && hitKey(first));
                  setQuery(value);
                }}
                onKeyDown={(event) => {
                  if (!needle || event.nativeEvent.isComposing || !visibleLinks.length) return;
                  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                    event.preventDefault();
                    const next = event.key === "ArrowDown" ? (active + 1) % visibleLinks.length
                      : active > 0 ? active - 1 : visibleLinks.length - 1;
                    setCursor(hitKey(visibleLinks[next]!));
                  } else if (event.key === "Enter") {
                    event.preventDefault();
                    const row = visibleLinks[active];
                    if (row) {
                      choose(row.view, row.target);
                      navigate({ view: row.view });
                    }
                  }
                }} />
              <kbd aria-hidden="true" className="settings-surface-search-shortcut">/</kbd>
            </div>
            <ul className="settings-surface-links" id={needle ? "settings-results" : undefined}
              role={needle ? "listbox" : undefined} aria-label={needle ? searchLabel : undefined}>
              {visibleLinks.map(({ view, label, Icon, target }, index) => (
                <li key={target ?? view} role={needle ? "presentation" : undefined}>
                  <PlaceLink
                    place={{ view }}
                    aria-label={label}
                    aria-current={section === view && !target ? "page" : undefined}
                    title={label}
                    role={needle ? "option" : undefined}
                    id={needle ? `settings-hit-${target ?? view}` : undefined}
                    aria-selected={needle ? index === active : undefined}
                    tabIndex={needle ? -1 : undefined}
                    onMouseMove={() => { if (needle) setCursor(target ?? view); }}
                    onClick={() => choose(view, target)}
                  >
                    <Icon className="size-4 shrink-0" />
                    <span>
                      {label}
                      {target && <small className="block text-xs text-muted-foreground">{view === "settings" ? t.profile : t.connections}</small>}
                    </span>
                  </PlaceLink>
                </li>
              ))}
            </ul>
            {query && visibleLinks.length === 0 && (
              <p role="status" className="px-2 py-2 text-sm text-muted-foreground">
                {language === "fr" ? "Aucun résultat" : "No results"}
              </p>
            )}
          </nav>
        )}
        <div className="settings-surface-pane">
          <header className="settings-surface-header">
            <h1 ref={heading} tabIndex={-1}>
              {!usage && <span aria-hidden="true">{t.settings} <span>/</span></span>}
              {title}
            </h1>
            {usage && <PlaceLink place={{ view: "settings" }} className="settings-surface-profile" aria-label={t.profile}
              onClick={() => heading.current?.focus()}>
              <UserRound className="hidden size-4" /><span>{t.profile}</span>
            </PlaceLink>}
            <a href={hrefOf(destination)} className="settings-surface-close" aria-label={t.back} title={t.back}
              onClick={(event) => {
                if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey || event.button !== 0) return;
                event.preventDefault();
                close();
              }}>
              <X className="size-4" />
            </a>
          </header>
          {children}
        </div>
      </div>
    </dialog>
  );
}
