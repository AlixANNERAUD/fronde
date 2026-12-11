import { useCallback, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { activity, findThreads, type Section } from "../model/threads";
import type { ThreadId, ThreadSummary } from "../protocol/generated";
import { PlaceLink } from "./PlaceLink";
import { Button, Input } from "./primitives";
import { X } from "./icons";

const sectionName: Record<Section, string> = {
  active: "Active",
  snoozed: "En pause",
  settled: "Réglée",
  archived: "Archivée",
};

type Props = {
  summaries: ThreadSummary[];
  current: ThreadId | undefined;
  children: ReactNode;
};

/** Search stays on this page. Only following a link asks the node for a conversation. */
export function ThreadSearch({ summaries, current, children }: Props) {
  const [query, setQuery] = useState("");
  const field = useRef<HTMLInputElement>(null);
  const results = useRef<HTMLUListElement>(null);
  const matches = useMemo(() => findThreads(summaries, query), [summaries, query]);
  // Recover focus only when a live update removed the result that held it.
  const restoreFocus = useCallback((link: HTMLAnchorElement | null) => {
    if (!link) return;
    return () => {
      if (document.activeElement !== link) return;
      queueMicrotask(() => {
        if (!link.isConnected && document.activeElement === document.body) field.current?.focus();
      });
    };
  }, []);
  const clear = () => {
    setQuery("");
    field.current?.focus();
  };
  const keys = (event: KeyboardEvent, index?: number) => {
    if (event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === "Escape" && query) {
      event.preventDefault();
      clear();
      return;
    }
    if (index === undefined || !matches?.length) return;
    const links = results.current?.querySelectorAll("a");
    if (event.key === "Enter" && index === -1) {
      event.preventDefault();
      links?.[0]?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const to = index + (event.key === "ArrowDown" ? 1 : -1);
      if (to < 0) field.current?.focus();
      else links?.[to]?.focus();
    }
  };
  const scroll = "-mx-1 min-h-0 flex-1 overflow-y-auto p-1";
  return (
    <>
      <div className="relative shrink-0">
        <Input
          ref={field}
          type="search"
          autoComplete="off"
          spellCheck={false}
          aria-label="Rechercher par titre"
          aria-describedby="thread-search-help"
          placeholder="Rechercher par titre"
          className="pr-11 [&::-webkit-search-cancel-button]:hidden"
          value={query}
          onChange={(event) => {
            if (results.current) results.current.scrollTop = 0;
            setQuery(event.target.value);
          }}
          onKeyDown={(event) => keys(event, -1)}
        />
        <span id="thread-search-help" className="sr-only">
          Les flèches parcourent les résultats. Entrée ouvre le premier. Échap efface la recherche.
        </span>
        {query && (
          <Button
            variant="ghost"
            size="icon"
            className="absolute top-0 right-0"
            aria-label="Effacer la recherche"
            onClick={clear}
            onKeyDown={(event) => keys(event)}
          >
            <X />
          </Button>
        )}
      </div>
      <p aria-live="polite" aria-atomic="true" className="px-1 text-xs text-muted-foreground empty:sr-only">
        {matches && (matches.length ? `${matches.length} résultat${matches.length > 1 ? "s" : ""}` : "Aucun résultat")}
      </p>
      {matches && (
        <ul ref={results} aria-label="Résultats de la recherche" className={scroll}>
          {matches.map(({ summary, section }, index) => (
            <li key={summary.id}>
              <PlaceLink
                ref={restoreFocus}
                place={{ view: "thread", id: summary.id }}
                aria-current={current === summary.id ? "page" : undefined}
                onKeyDown={(event) => keys(event, index)}
                className="flex min-h-11 flex-col gap-1 rounded-md p-2 outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring aria-[current=page]:bg-accent"
              >
                <span className="text-sm font-medium wrap-anywhere">{summary.title}</span>
                <span className="text-xs text-muted-foreground">
                  {sectionName[section]} · {summary.parent !== undefined && "sous-agent · "}
                  <time dateTime={summary.updated_at}>{activity(new Date(summary.updated_at), new Date())}</time>
                </span>
              </PlaceLink>
            </li>
          ))}
        </ul>
      )}
      {/* Keep the open sections, scroll position and current thread's read tracking while searching. */}
      <div hidden={!!matches} className={scroll}>{children}</div>
    </>
  );
}
