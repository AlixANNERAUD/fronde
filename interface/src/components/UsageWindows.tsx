import { useEffect, useReducer } from "react";
import { useLanguage } from "../Language";
import { dateTime, type Language } from "../model/language";
import { coverageGap, nextKnownReset, type Limit } from "../model/limits";
import { reserveState, windowLabel } from "../model/usage";
import { Badge, cn } from "./primitives";

// One display timer for the next observation or reset, not a poll. Recheck on resume
// even without a deadline: the device clock or time zone can change while away.
export function useDisplayClock(deadline: number | undefined) {
  const [tick, redraw] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    // Bound long delays well below the browser's signed 32-bit timeout limit.
    const timer = deadline === undefined ? undefined
      : setTimeout(redraw, Math.max(0, Math.min(deadline - Date.now(), 86_400_000)));
    const visible = () => { if (!document.hidden) redraw(); };
    document.addEventListener("visibilitychange", visible);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [deadline, tick]);
}

/** Round only the visible future reset, never the deadline or observation. */
export function resetTime(at: number, language: Language) {
  return dateTime(new Date(Math.ceil(at / 60_000) * 60_000).toISOString(), language);
}

export function UpcomingReset({ at, next }: { at: number; next: boolean }) {
  const { t, language } = useLanguage();
  return (
    <span>
      {next ? t.nextKnownReset : t.resets} <time dateTime={new Date(at).toISOString()}>{resetTime(at, language)}</time>
    </span>
  );
}

type AccountProps = { account: string; provider: string };

/** Both the comparison page and the chat menu show the same dated, account-labelled readings. */
export function UsageWindows({ windows, reserve, comparison, ...details }: AccountProps & {
  windows: Limit[]; reserve: number; comparison?: boolean;
}) {
  const { t, language } = useLanguage();
  if (!windows.length) return <p className="text-sm text-muted-foreground">{t.noReadings}</p>;
  const next = nextKnownReset(windows);
  const gap = comparison ? coverageGap(windows) : undefined;
  return (
    <>
      {gap && <p className="text-sm text-muted-foreground">{t.usageGap[gap]}</p>}
      <ReserveNotice windows={windows} reserve={reserve} warningsOnly={comparison} />
      <ul className="divide-y">
        {windows.map((row) => <WindowRow key={row.kind} row={row} next={next} {...details} />)}
      </ul>
      {(["session", "weekly"] as const).map((kind) => !windows.some((row) => row.kind === kind) && (
        <p key={kind} className="text-sm text-muted-foreground">{t.missingWindow(windowLabel(kind, language))}</p>
      ))}
    </>
  );
}

function WindowRow({ row, account, provider, next }: AccountProps & { row: Limit; next?: number }) {
  const { t, language } = useLanguage();
  const { kind, observed, resets, expired, used, status } = row;
  const name = windowLabel(kind, language);
  const value = used === undefined ? t.unknownUsage : row.belowOne !== undefined ? t.usageBelowOne : t.usageUsed(used);
  function time(at: number) {
    const iso = new Date(at).toISOString();
    return <time dateTime={iso}>{dateTime(iso, language)}</time>;
  }
  let reset = <span>{row.historical ? t.historical : t.unknownReset}</span>;
  if (expired) reset = <span>{t.resetSince}{resets !== undefined && <> · {time(resets)}</>}</span>;
  else if (resets !== undefined) {
    reset = <UpcomingReset at={resets} next={observed !== undefined && resets === next} />;
  }
  return (
    <li className="flex flex-col gap-2 py-3 text-sm first:pt-0 last:pb-0">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium">{name}</span>
        {status && (
          <Badge className="max-w-full" variant={status === "rejected" ? "destructive" : "secondary"}>
            {kind === "extra" && status === "warning" ? t.extraWarning : t.usageStatus[status]}
          </Badge>
        )}
        <span className="ml-auto font-medium tabular-nums">{value}</span>
      </div>
      {used !== undefined && (
        <meter className="limit-meter h-2 w-full" min={0} max={100} value={row.belowOne ?? used}
          aria-label={`${provider} · ${account} · ${name}`} aria-valuetext={value} />
      )}
      <div className="flex flex-wrap justify-between gap-x-3 gap-y-1 text-xs text-muted-foreground tabular-nums">
        <span>{observed === undefined ? t.unknownObservation : <>{t.observed} {time(observed)}</>}</span>
        {reset}
      </div>
    </li>
  );
}

const pauseWithoutReset: Record<Language, string> = {
  fr: "Tâches de fond en pause sur ce compte. Date de réinitialisation non communiquée pour cette alerte.",
  en: "Background work paused on this account. Reset time not reported for this warning.",
};

function ReserveNotice({ windows, reserve, warningsOnly }: {
  windows: Limit[]; reserve: number; warningsOnly?: boolean;
}) {
  const { t, language } = useLanguage();
  const result = reserveState(windows, reserve);
  if (warningsOnly && result.state !== "near" && result.state !== "paused") return null;
  const label = t.usageReserve;
  const text = result.state === "paused"
    ? (result.until === undefined ? pauseWithoutReset[language] : label.paused(t.percentage(reserve), resetTime(result.until, language)))
    : result.state === "off" || result.state === "unknown" ? label[result.state] : label[result.state](t.percentage(reserve));
  return (
    <p className={cn(
      "rounded-md bg-muted p-2 text-xs",
      result.state === "near" && "bg-amber-100 text-amber-950 dark:bg-amber-900/50 dark:text-amber-50",
      result.state === "paused" && "bg-orange-200 text-orange-950 dark:bg-orange-900/60 dark:text-orange-50",
    )}>{text}</p>
  );
}
