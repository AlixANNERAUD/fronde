import { useCallback, useId, useLayoutEffect, useRef, useState, type MouseEvent } from "react";
import { useLanguage } from "../Language";
import type { ChildPreview } from "../model/childPreview";
import type { Overview } from "../model/threads";
import type { ThreadId } from "../protocol/generated";
import { ChevronRight, FileText, Plus, X } from "./icons";
import { PlaceLink } from "./PlaceLink";
import { Button, buttonClass } from "./primitives";

type Props = {
  stream: number;
  getOverview: () => Overview | undefined;
  getPreview: (id: ThreadId) => ChildPreview | undefined;
  onPreview: (preview: ChildPreview) => void;
  menuButton: string;
  onChanges?: () => void;
};

// Cancel both the browser default and PlaceLink's own handler for a stale destination.
function guard(valid: () => boolean | undefined) {
  const check = (event: MouseEvent<HTMLAnchorElement>) => {
    if (valid()) return;
    event.preventDefault();
    event.stopPropagation();
  };
  return { onClickCapture: check, onAuxClickCapture: check };
}

const FOCUS = "focus-visible:outline-hidden focus-visible:outline-offset-0 focus-visible:ring-muted-foreground";

/** Expanding the title's Actions group never opens a viewer by itself. */
export function ThreadOverview({ stream, getOverview, menuButton, onChanges, getPreview, onPreview }: Props) {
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
        {overview?.children.map((child) => {
          const listed = () => current()?.children.some(({ id }) => id === child.id);
          const preview = getPreview(child.id);
          return (
            <div key={child.id} className="flex items-center gap-1">
              <PlaceLink
                {...guard(listed)}
                ref={restore}
                place={{ view: "thread", id: child.id }}
                title={child.title}
                className={buttonClass({
                  variant: "ghost",
                  className: "flex h-auto min-w-0 flex-1 flex-col items-start gap-0 px-3 py-1.5 md:h-auto",
                })}
              >
                <span className="w-full truncate">{child.title}</span>{" "}
                <span className="text-xs text-muted-foreground">
                  {t.childStatus[child.open_requests > 0 ? "waiting" : child.status]}
                </span>
              </PlaceLink>
              {preview && (
                <Button
                  ref={restore}
                  variant="ghost"
                  size="icon"
                  aria-label={t.showChild(child.title)}
                  title={t.showChild(child.title)}
                  className={FOCUS}
                  onClick={() => {
                    if (listed() && getPreview(child.id)?.key === preview.key) onPreview(preview);
                  }}
                >
                  <Plus />
                </Button>
              )}
            </div>
          );
        })}
        {overview?.more && (
          <PlaceLink
            {...guard(() => current()?.more)}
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

// A receipt can replace either view while its link or close button has focus.
// The tabpanel survives both views; leave an editor outside it alone.
function keepPreviewFocus(view: HTMLDivElement | null) {
  if (!view) return;
  return () => {
    if (view.contains(document.activeElement)) {
      view.closest<HTMLElement>('[role="tabpanel"]')?.focus({ preventScroll: true });
    }
  };
}

/** Current status from the list, optional last turn from the parent stream. No second chat. */
export function ChildTab({ preview, waiting, current, onClose }: {
  preview?: ChildPreview;
  waiting?: boolean;
  current: () => boolean;
  onClose: () => void;
}) {
  const { t, language } = useLanguage();
  if (!preview) {
    return (
      <div ref={keepPreviewFocus} className="space-y-4 p-4 text-sm">
        <p role="status">{waiting ? t.reviewPending : t.childUnavailable}</p>
        <Button size="small" variant="outline" className={FOCUS} onClick={onClose}>{t.closeChild}</Button>
      </div>
    );
  }
  const { child, lastTurn } = preview;
  return (
    <div ref={keepPreviewFocus} className="flex h-full min-h-0 flex-col">
      <div className="flex h-11 shrink-0 items-center gap-1 border-b px-2">
        <Button size="icon" variant="ghost" aria-label={t.closeChild} title={t.closeChild}
          className={FOCUS} onClick={onClose}>
          <X />
        </Button>
        <span className="px-2 text-sm text-muted-foreground" role="status">
          {t.childStatus[child.open_requests > 0 ? "waiting" : child.status]}
        </span>
      </div>
      <div className="min-h-0 flex-1 space-y-4 overflow-auto p-4 text-sm">
        <h2 className="text-base font-semibold wrap-anywhere" dir="auto">{child.title}</h2>
        {lastTurn && (
          <dl className="space-y-1">
            <dt className="text-xs text-muted-foreground">{t.lastChildTurn}</dt>
            <dd className="flex flex-wrap items-baseline justify-between gap-1">
              <span>{t.childOutcome[lastTurn.outcome]}</span>
              <time className="text-xs text-muted-foreground" dateTime={lastTurn.at}>
                {new Date(lastTurn.at).toLocaleString(language, { dateStyle: "short", timeStyle: "short" })}
              </time>
            </dd>
          </dl>
        )}
        <PlaceLink {...guard(current)} place={{ view: "thread", id: child.id }}
          className={buttonClass({ variant: "outline", size: "small", className: FOCUS })}>
          {t.openChild} <ChevronRight />
        </PlaceLink>
      </div>
    </div>
  );
}
