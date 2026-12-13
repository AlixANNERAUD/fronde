import { useEffect, useReducer } from "react";
import { useLanguage } from "../Language";
import { dateTime, type Language } from "../model/language";
import type { Limit } from "../model/limits";
import { windowLabel } from "../model/usage";
import { Badge } from "./primitives";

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

type AccountProps = { account: string; provider: string };

/** Both the comparison page and the chat menu show the same dated, account-labelled readings. */
export function UsageWindows({ windows, ...details }: AccountProps & { windows: Limit[] }) {
  const { t, language } = useLanguage();
  if (!windows.length) return <p className="text-sm text-muted-foreground">{t.noReadings}</p>;
  return (
    <>
      <ul className="divide-y">
        {windows.map((row) => <WindowRow key={row.kind} row={row} {...details} />)}
      </ul>
      {(["session", "weekly"] as const).map((kind) => !windows.some((row) => row.kind === kind) && (
        <p key={kind} className="text-sm text-muted-foreground">{t.missingWindow(windowLabel(kind, language))}</p>
      ))}
    </>
  );
}

function WindowRow({ row, account, provider }: AccountProps & { row: Limit }) {
  const { t, language } = useLanguage();
  const { kind, observed, resets, expired, used, status } = row;
  const name = windowLabel(kind, language);
  const value = used === undefined ? t.unknownUsage : t.usageUsed(used);
  function time(at: number, upcoming = false) {
    const iso = new Date(at).toISOString();
    return <time dateTime={iso}>{upcoming ? resetTime(at, language) : dateTime(iso, language)}</time>;
  }
  let reset = <span>{row.historical ? t.historical : t.unknownReset}</span>;
  if (expired) reset = <span>{t.resetSince}{resets !== undefined && <> · {time(resets)}</>}</span>;
  else if (resets !== undefined) reset = <span>{t.resets} {time(resets, true)}</span>;
  return (
    <li className="flex flex-col gap-2 py-3 text-sm first:pt-0 last:pb-0">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-medium">{name}</span>
        {status && (
          <Badge variant={status === "rejected" ? "destructive" : "secondary"}>
            {kind === "extra" && status === "warning" ? t.extraInUse : t.usageStatus[status]}
          </Badge>
        )}
        <span className="ml-auto font-medium tabular-nums">{value}</span>
      </div>
      {used !== undefined && (
        <meter className="limit-meter h-2 w-full" min={0} max={100} value={used}
          aria-label={`${provider} · ${account} · ${name}`} aria-valuetext={value} />
      )}
      <div className="flex flex-wrap justify-between gap-x-3 gap-y-1 text-xs text-muted-foreground tabular-nums">
        <span>{observed === undefined ? t.unknownObservation : <>{t.observed} {time(observed)}</>}</span>
        {reset}
      </div>
    </li>
  );
}
