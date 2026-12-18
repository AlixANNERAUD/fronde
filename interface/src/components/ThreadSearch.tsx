import { useCallback, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { useLanguage } from "../Language";
import { activity, findThreads } from "../model/threads";
import type { ThreadId, ThreadSummary } from "../protocol/generated";
import { PlaceLink } from "./PlaceLink";
import { Button, Input } from "./primitives";
import { X } from "./icons";

type Props = {
  summaries: ThreadSummary[];
  current: ThreadId | undefined;
  create: ReactNode;
  children: ReactNode;
};

/** Search stays on this page. Only following a link asks the node for a conversation. */
export function ThreadSearch({ summaries, current, create, children }: Props) {
  const { t: { threadList: labels } } = useLanguage();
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
  // Keep absolutely positioned screen reader labels inside the scroller when the inbox opens.
  const scroll = "relative -mx-1 min-h-0 flex-1 overflow-y-auto p-1";
  return (
    <>
      <div className="thread-list-controls">
        <div className="thread-list-search relative min-w-0">
          <svg aria-hidden="true" className="thread-search-glyph" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8">
            <circle cx="10.5" cy="10.5" r="5.5" />
            <path d="m15 15 5 5" />
          </svg>
          <Input
            ref={field}
            type="search"
            autoComplete="off"
            spellCheck={false}
            aria-label={labels.search}
            aria-describedby="thread-search-help"
            placeholder={labels.search}
            className="pr-11 [&::-webkit-search-cancel-button]:hidden"
            value={query}
            onChange={(event) => {
              if (results.current) results.current.scrollTop = 0;
              setQuery(event.target.value);
            }}
            onKeyDown={(event) => keys(event, -1)}
          />
          <span id="thread-search-help" className="sr-only">
            {labels.searchHelp}
          </span>
          {query && (
            <Button
              variant="ghost"
              size="icon"
              className="absolute top-0 right-0"
              aria-label={labels.clear}
              onClick={clear}
              onKeyDown={(event) => keys(event)}
            >
              <X />
            </Button>
          )}
        </div>
        {create}
      </div>
      <p aria-live="polite" aria-atomic="true" className="px-1 text-xs text-muted-foreground empty:sr-only">
        {matches && labels.count(matches.length)}
      </p>
      {matches && (
        <ul ref={results} aria-label={labels.results} className={scroll}>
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
                  {labels.section[section]} · {summary.parent !== undefined && `${labels.child} · `}
                  <time dateTime={summary.updated_at}>{activity(new Date(summary.updated_at), new Date())}</time>
                </span>
              </PlaceLink>
            </li>
          ))}
        </ul>
      )}
      {/* Keep the open sections and scroll position while searching. */}
      <div hidden={!!matches} className={scroll}>{children}</div>
    </>
  );
}
