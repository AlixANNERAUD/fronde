// The subscription meter in the chat header: a pill with the window nearest its line, coloured
// by how full it is, which opens a panel with each window.

import { useState, type KeyboardEvent } from "react";
import { meter, type Level, type Meter, type Usage } from "../model/usage";
import { focusSoon } from "../page";
import { cn } from "./primitives";

/** The colours by level, a word beside each so that colour is never the only cue. */
const LEVEL_CLASSES: Record<Level, string> = {
  low: "bg-muted text-muted-foreground",
  near: "bg-amber-100 text-amber-950 dark:bg-amber-900/50 dark:text-amber-50",
  paused: "bg-orange-200 text-orange-950 dark:bg-orange-900/60 dark:text-orange-50",
  rejected: "bg-destructive text-white",
};

const LEVEL_WORDS: Record<Level, string> = {
  low: "",
  near: "proche de la réserve",
  paused: "réserve atteinte",
  rejected: "limite atteinte",
};

/** The page's offset from UTC at an instant, daylight saving time included. */
const offset = (at: number) => -new Date(at).getTimezoneOffset();

export function UsageMeter({ usage }: { usage: Usage }) {
  const [shown, setShown] = useState(false);
  // Read at each render, including when the panel opens, to account for quota resets.
  const now = Date.now();
  const readings = new Map<string, Meter>();
  for (const reading of usage.readings) {
    const details = meter(reading, usage.reserve, now, offset);
    if (details) readings.set(reading.account, details);
  }
  const summary = readings.values().next().value;
  if (!summary && usage.accounts.length === 0) return null;
  const level = summary?.level ?? "low";
  const close = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !shown) return;
    event.preventDefault();
    setShown(false);
    focusSoon("usage-meter");
  };
  return (
    <div className="max-w-full shrink-0 md:relative" onKeyDown={close}>
      <button
        id="usage-meter"
        type="button"
        data-level={level}
        aria-label={`Abonnements : ${summary?.label ?? "utilisation inconnue"}`}
        aria-expanded={shown}
        aria-controls="usage-panel"
        onClick={() => setShown(!shown)}
        className={cn(
          "inline-flex min-h-11 min-w-11 max-w-full items-center justify-center rounded-full px-3 text-xs font-medium whitespace-nowrap tabular-nums outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-8",
          LEVEL_CLASSES[level],
        )}
      >
        <span className="truncate">{summary?.pill ?? "Abonnements"}</span>
      </button>
      {shown && (
        <>
          {/* A tap anywhere else closes the panel. */}
          <div className="fixed inset-0 z-10" aria-hidden="true" onClick={() => setShown(false)} />
          <div
            id="usage-panel"
            role="group"
            aria-label="Utilisation des abonnements"
            className="absolute top-full right-2 z-20 mt-1 flex max-h-[70dvh] w-72 max-w-[calc(100vw-2rem)] flex-col gap-2 overflow-y-auto rounded-md border bg-popover p-3 text-sm text-popover-foreground shadow-md md:right-0"
          >
            {usage.accounts.length === 0 && summary && <Details meter={summary} />}
            {usage.accounts.map((account) => {
              const details = readings.get(account.account);
              return (
                <section key={account.account} className="flex flex-col gap-2 border-b pb-2 last:border-b-0 last:pb-0">
                  <h3 className="font-medium">{account.account}</h3>
                  <p className="text-xs">
                    {account.running} en cours, {account.idle} au repos, {account.queued} en attente
                  </p>
                  {details ? (
                    <Details meter={details} />
                  ) : (
                    <p className="text-xs text-muted-foreground">Utilisation inconnue</p>
                  )}
                </section>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}

function Details({ meter }: { meter: Meter }) {
  return (
    <>
      <ul className="flex flex-col gap-2">
        {meter.rows.map((row) => (
          <li key={row.name} className="flex flex-col">
            <div className="flex items-baseline justify-between gap-2">
              <span className="font-medium">{row.name}</span>
              <span className={cn("rounded-full px-2 text-xs tabular-nums", LEVEL_CLASSES[row.level])}>
                {row.used}
              </span>
            </div>
            {(row.status || LEVEL_WORDS[row.level]) && (
              <span className="text-xs">{row.status ?? LEVEL_WORDS[row.level]}</span>
            )}
            {row.reset && <span className="text-xs text-muted-foreground">{row.reset}</span>}
          </li>
        ))}
      </ul>
      <p className="border-t pt-2 text-xs">{meter.background}</p>
      <p className="text-xs text-muted-foreground">{meter.age}</p>
    </>
  );
}
