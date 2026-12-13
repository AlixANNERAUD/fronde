import { useState } from "react";
import { useLanguage } from "../Language";
import { groupLimits, type AccountLimits } from "../model/limits";
import { providerName } from "../model/settings";
import { reserveState, type Usage } from "../model/usage";
import { focusSoon } from "../page";
import { ChevronRight, X } from "./icons";
import { PlaceLink } from "./PlaceLink";
import { Badge, Button, buttonClass, cn } from "./primitives";
import { UsageWindows, resetTime, useDisplayClock } from "./UsageWindows";

// Thread summaries identify the provider, not the subscription. No reading, even the first
// default's, can stand in for the account of the conversation in the header.
export function UsageMeter({ usage }: { usage: Usage }) {
  return usage.accounts.length ? <Subscriptions usage={usage} /> : null;
}

function Subscriptions({ usage }: { usage: Usage }) {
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
        size="small"
        aria-expanded={shown}
        aria-controls={shown ? "usage-panel" : undefined}
        onClick={() => setShown(!shown)}
        className="min-w-11 max-w-full rounded-full bg-muted text-xs text-muted-foreground"
      >
        <span className="truncate">{t.subscriptions}</span>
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
  return (
    <section className="flex flex-col gap-2 border-t pt-2">
      <button
        type="button"
        aria-expanded={expanded}
        className="flex min-h-11 items-center justify-between gap-2 rounded-md text-left font-medium hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50"
        onClick={() => setExpanded(!expanded)}
      >
        {provider} · {account}
        <ChevronRight className={cn("size-4 shrink-0", expanded && "rotate-90")} />
      </button>
      <p className="text-xs text-muted-foreground">{t.accountActivity(running, idle, queued)}</p>
      {expanded && (
        <>
          {!!windows.length && <ReserveNotice item={item} reserve={reserve} />}
          <UsageWindows account={account} windows={windows} provider={provider} />
        </>
      )}
    </section>
  );
}

function ReserveNotice({ item, reserve }: { item: AccountLimits; reserve: number }) {
  const { t, language } = useLanguage();
  const result = reserveState(item.windows, reserve);
  const label = t.usageReserve;
  const text = result.state === "paused"
    ? label.paused(t.percentage(reserve), resetTime(result.until, language))
    : result.state === "off" || result.state === "unknown" ? label[result.state] : label[result.state](t.percentage(reserve));
  return (
    <p className={cn(
      "rounded-md bg-muted p-2 text-xs",
      result.state === "near" && "bg-amber-100 text-amber-950 dark:bg-amber-900/50 dark:text-amber-50",
      result.state === "paused" && "bg-orange-200 text-orange-950 dark:bg-orange-900/60 dark:text-orange-50",
    )}>{text}</p>
  );
}
