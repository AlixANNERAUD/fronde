import { useCallback, useId, useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { useLanguage } from "../Language";
import type { Overview } from "../model/threads";
import type { ThreadId } from "../protocol/generated";
import { ChevronRight, FileText } from "./icons";
import { PlaceLink } from "./PlaceLink";
import { Button, buttonClass } from "./primitives";

type Props = {
  stream: number;
  getOverview: () => Overview | undefined;
  menuButton: string;
  onChanges?: () => void;
};

/** A disclosure in the title's Actions group. Only the explicit Changes action opens a viewer. */
export function ThreadOverview({ stream, getOverview, menuButton, onChanges }: Props) {
  const { t } = useLanguage();
  const id = useId();
  const [shown, setShown] = useState(false);
  const group = useRef<HTMLDivElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  // A list update can precede its redraw. Read again when expanding and when following
  // a link: neither the parent nor its children may outlive the stream that listed them.
  function current() {
    const latest = getOverview();
    return latest?.stream === stream && (onChanges || latest.children.length) ? latest : undefined;
  }
  const overview = shown ? current() : undefined;
  // Cancel both the browser default and PlaceLink's own handler for a stale destination.
  function guard(child?: ThreadId) {
    const check = (event: MouseEvent<HTMLAnchorElement>) => {
      const latest = current();
      if (child === undefined ? latest?.more : latest?.children.some(({ id }) => id === child)) return;
      event.preventDefault();
      event.stopPropagation();
    };
    return { onClickCapture: check, onAuxClickCapture: check };
  }
  // A fresh list can remove the focused link or the entire overview, but must not take
  // focus back from someone who has already moved on to the editor or another action.
  const restore = useCallback((element: HTMLElement | null) => {
    if (!element) return;
    return () => {
      if (document.activeElement === element) toggle.current?.focus();
    };
  }, []);
  useLayoutEffect(() => {
    const current = group.current;
    return () => {
      if (current?.contains(document.activeElement)) document.getElementById(menuButton)?.focus();
    };
  }, [menuButton]);
  return (
    <div
      ref={group}
      className="shrink-0"
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !overview) return;
        event.stopPropagation();
        event.preventDefault();
        setShown(false);
        toggle.current?.focus();
      }}
    >
      <Button
        ref={toggle}
        variant="ghost"
        className="w-full justify-start"
        aria-expanded={!!overview}
        aria-controls={id}
        onClick={() => setShown(!shown && !!current())}
      >
        <ChevronRight className={overview ? "rotate-90" : undefined} />
        {t.overview}
      </Button>
      <section id={id} aria-label={t.overview} hidden={!overview} className="mb-1 rounded-md bg-muted/50 p-1">
        {overview?.children.map((child) => (
          <PlaceLink
            key={child.id}
            {...guard(child.id)}
            ref={restore}
            place={{ view: "thread", id: child.id }}
            title={child.title}
            className={buttonClass({
              variant: "ghost",
              className: "flex h-auto w-full flex-col items-start gap-0 px-3 py-1.5 md:h-auto",
            })}
          >
            <span className="w-full truncate">{child.title}</span>{" "}
            <span className="text-xs text-muted-foreground">
              {t.childStatus[child.open_requests > 0 ? "waiting" : child.status]}
            </span>
          </PlaceLink>
        ))}
        {overview?.more && (
          <PlaceLink
            {...guard()}
            ref={restore}
            place={{ view: "list" }}
            className={buttonClass({ variant: "ghost", className: "w-full justify-start px-3" })}
          >
            {t.allThreads}
          </PlaceLink>
        )}
        {overview && onChanges && (
          <Button ref={restore} variant="ghost" className="w-full justify-start px-3" onClick={onChanges}>
            <FileText />
            {t.changes}
          </Button>
        )}
      </section>
    </div>
  );
}
