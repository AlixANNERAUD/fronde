import { useId, useState } from "react";
import { useLanguage } from "../Language";
import { groupLimits, nextKnownReset, type AccountLimits } from "../model/limits";
import { providerName } from "../model/settings";
import type { Usage } from "../model/usage";
import { focusSoon } from "../page";
import { ChevronRight, X } from "./icons";
import { PlaceLink } from "./PlaceLink";
import { Badge, Button, buttonClass, cn } from "./primitives";
import { UpcomingReset, UsageWindows, useDisplayClock } from "./UsageWindows";

// Thread summaries identify the provider, not the subscription. No reading, even the first
// default's, can stand in for the account of the conversation in the header.
export function UsageMeter({ usage, iconOnly = false }: { usage: Usage; iconOnly?: boolean }) {
  return usage.accounts.length ? <Subscriptions usage={usage} iconOnly={iconOnly} /> : null;
}

function Subscriptions({ usage, iconOnly }: { usage: Usage; iconOnly: boolean }) {
  const { t } = useLanguage();
  const [shown, setShown] = useState(false);
  const close = () => {
    setShown(false);
    focusSoon("usage-meter");
  };
  return (
    <div className="max-w-full shrink-0 md:relative" onKeyDown={(event) => {
      if (event.key !== "Escape" || !shown) return;
      event.preventDefault();
      close();
    }}>
      <Button
        id="usage-meter"
        variant="ghost"
        size={iconOnly ? "icon" : "small"}
        aria-label={t.subscriptions}
        title={iconOnly ? t.subscriptions : undefined}
        aria-expanded={shown}
        aria-controls={shown ? "usage-panel" : undefined}
        onClick={() => setShown(!shown)}
        className="min-w-11 max-w-full rounded-full bg-muted text-xs text-muted-foreground"
      >
        {iconOnly ? (
          <>
            <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round">
              <path d="M5 18V11m7 7V5m7 13v-4" />
            </svg>
            <span className="sr-only">{t.subscriptions}</span>
          </>
        ) : <span className="truncate">{t.subscriptions}</span>}
      </Button>
      {shown && (
        <>
          <div className="fixed inset-0 z-10" aria-hidden="true" onClick={() => setShown(false)} />
          <UsagePanel usage={usage} close={close} />
        </>
      )}
    </div>
  );
}

function UsagePanel({ usage, close }: { usage: Usage; close: () => void }) {
  const { t } = useLanguage();
  const { groups, nextChange } = groupLimits(usage, Date.now());
  useDisplayClock(nextChange);
  return (
    <div
      id="usage-panel"
      role="group"
      aria-label={t.subscriptionUsage}
      className="absolute top-full right-2 z-20 mt-1 flex max-h-[70dvh] w-80 max-w-[calc(100vw-1rem)] flex-col gap-2 overflow-y-auto scroll-pt-16 rounded-md border bg-popover px-3 pb-3 text-sm wrap-anywhere text-popover-foreground shadow-md md:right-0"
    >
      <div className="sticky top-0 z-10 flex shrink-0 flex-wrap items-center justify-between gap-1 bg-popover pt-1">
        <Badge variant="secondary">{t.usageNode}</Badge>
        <PlaceLink place={{ view: "usage" }} className={buttonClass({ variant: "ghost", size: "small", className: "px-1" })}>
          {t.usageLimits} <ChevronRight />
        </PlaceLink>
        <Button size="icon" variant="ghost" aria-label={t.closePanel} onClick={close}><X /></Button>
      </div>
      {!groups.size && <p role="status">{t.usageUnmatched}</p>}
      {[...groups].map(([provider, accounts]) => (
        <div key={provider} className="flex flex-col gap-2">
          {accounts.map((item) => <AccountRow key={item.account} item={item} reserve={usage.reserve} />)}
        </div>
      ))}
    </div>
  );
}

function AccountRow({ item, reserve }: { item: AccountLimits; reserve: number }) {
  const { t } = useLanguage();
  const [expanded, setExpanded] = useState(false);
  const { account, running, idle, queued, windows } = item;
  const provider = providerName(item.provider);
  const resetId = useId();
  const next = expanded ? undefined : nextKnownReset(windows);
  return (
    <section className="flex flex-col gap-2 border-t pt-2">
      <button
        type="button"
        aria-expanded={expanded}
        aria-describedby={next === undefined ? undefined : resetId}
        className="flex min-h-11 items-center justify-between gap-2 rounded-md text-left font-medium hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50"
        onClick={() => setExpanded(!expanded)}
      >
        {provider} · {account}
        <ChevronRight className={cn("size-4 shrink-0", expanded && "rotate-90")} />
      </button>
      <p className="text-xs text-muted-foreground">{t.accountActivity(running, idle, queued)}</p>
      {next !== undefined && (
        <p id={resetId} className="text-xs text-muted-foreground tabular-nums"><UpcomingReset at={next} next /></p>
      )}
      {expanded && <UsageWindows account={account} windows={windows} provider={provider} reserve={reserve} />}
    </section>
  );
}
