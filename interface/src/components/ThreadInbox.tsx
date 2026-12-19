import { useRef, useState } from "react";
import { useLanguage } from "../Language";
import { trayCount, type Tray } from "../model/tray";
import { ChevronRight } from "./icons";
import { Badge, Button, cn } from "./primitives";

const focus = "focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-foreground";

/** A list snapshot has counts, not card or log IDs. Never open a cached chat from it. */
export function ThreadInbox({ tray, current }: { tray: Tray; current: () => boolean }) {
  const { t } = useLanguage();
  const [expanded, setExpanded] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);

  return (
    <section
      aria-label={t.pendingRequests}
      className="shrink-0 border-b px-2 py-1"
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !expanded || event.defaultPrevented || event.nativeEvent.isComposing) return;
        // Close only this disclosure, not the surrounding conversation dialog.
        event.preventDefault();
        if (event.repeat) return;
        setExpanded(false);
        toggle.current?.focus();
      }}
    >
      <Button
        ref={toggle}
        variant="ghost"
        className={cn("w-full justify-start px-2", focus)}
        aria-expanded={expanded}
        aria-controls={expanded ? "pending-threads" : undefined}
        onClick={() => {
          if (expanded || (current() && tray.elsewhere.every(tray.stillWaiting))) setExpanded(!expanded);
        }}
      >
        <ChevronRight className={expanded ? "rotate-90" : undefined} />
        <span aria-live="polite" aria-atomic="true">{t.pendingCount(trayCount(tray))}</span>
      </Button>
      {expanded && (
        <ul
          id="pending-threads"
          aria-label={t.pendingRequests}
          tabIndex={0}
          className={cn("relative max-h-[5.75rem] overflow-y-auto rounded-md p-0.5 md:max-h-[9.25rem] [@media(max-height:21rem)]:max-h-12", focus)}
        >
          {tray.elsewhere.map((item) => (
            <li key={item.thread} className="flex min-h-11 items-center gap-2 px-2 text-sm md:min-h-9">
              <bdi className="truncate">{item.title}</bdi>
              <span className="shrink-0 text-xs text-muted-foreground">#{item.thread}</span>
              <Badge className="ms-auto tabular-nums">
                <span aria-hidden="true">{item.count}</span>
                <span className="sr-only">{t.pendingCount(item.count)}</span>
              </Badge>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
