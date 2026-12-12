import { useEffect, useReducer, useRef } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Badge, buttonClass, Card, CardContent, CardHeader } from "../components/primitives";
import { useLanguage } from "../Language";
import { dateTime } from "../model/language";
import { groupLimits, type Limit } from "../model/limits";
import { providerName } from "../model/settings";
import { windowLabel, type Usage } from "../model/usage";
import type { ThreadId } from "../protocol/generated";
import type { Status } from "../session";

// One display timer for the next observation or reset, not a poll. Recheck on resume
// even without a deadline: the device clock or time zone can change while away.
function useDisplayClock(deadline: number | undefined) {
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

type Props = { thread: ThreadId; status: Status; usage: Usage | undefined };

export function UsagePage({ thread, status, usage }: Props) {
  const { t } = useLanguage();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  const limits = status === "open" && usage ? groupLimits(usage, Date.now()) : undefined;
  useDisplayClock(limits?.nextChange);
  const notice = status !== "open" ? t[status] : !limits ? t.usagePending : !limits.groups.size ? t.usageEmpty : undefined;

  return (
    <div className="flex h-dvh flex-col">
      <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
        <div className="mx-auto flex min-h-12 max-w-3xl items-center gap-1 px-2 md:px-4">
          <PlaceLink place={{ view: "thread", id: thread }} className={ICON_LINK} aria-label={t.back}>
            <ArrowLeft />
          </PlaceLink>
          <h1 ref={heading} tabIndex={-1} className="font-semibold outline-none">{t.usageLimits}</h1>
          <PlaceLink place={{ view: "settings" }} className={buttonClass({ variant: "ghost", className: "ml-auto px-2" })}>
            {t.profile}
          </PlaceLink>
        </div>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto" tabIndex={0} aria-label={t.usageLimits}>
        <div className="mx-auto flex max-w-3xl flex-col gap-6 px-4 py-4 pb-[max(1rem,env(safe-area-inset-bottom))] wrap-anywhere">
          <p className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
            <Badge variant="secondary">{t.usageNode}</Badge> {t.usageScope}
          </p>
          {notice && <p role="status" className="text-sm">{notice}</p>}
          {limits && [...limits.groups].map(([id, accounts]) => {
            const provider = id === undefined ? t.unknownProvider : providerName(id);
            return (
              <section key={id ?? ""} aria-label={provider} className="flex flex-col gap-3">
                <h2 className="text-lg font-semibold">{provider}</h2>
                {accounts.map(({ account, windows }) => (
                  <article key={account} aria-label={account}>
                    <AccountLimits account={account} windows={windows} provider={provider} />
                  </article>
                ))}
              </section>
            );
          })}
        </div>
      </main>
    </div>
  );
}

type AccountProps = { account: string; provider: string };

function AccountLimits({ windows, ...details }: AccountProps & { windows: Limit[] }) {
  const { t, language } = useLanguage();
  return (
    <Card>
      <CardHeader><h3 className="text-base font-medium text-foreground">{details.account}</h3></CardHeader>
      <CardContent>
        {!windows.length ? <p className="text-sm text-muted-foreground">{t.noReadings}</p> : (
          <>
            <ul className="divide-y">
              {windows.map((row) => <WindowRow key={row.kind} row={row} {...details} />)}
            </ul>
            {(["session", "weekly"] as const).map((kind) => !windows.some((row) => row.kind === kind) && (
              <p key={kind} className="text-sm text-muted-foreground">{t.missingWindow(windowLabel(kind, language))}</p>
            ))}
          </>
        )}
      </CardContent>
    </Card>
  );
}

function WindowRow({ row, account, provider }: AccountProps & { row: Limit }) {
  const { t, language } = useLanguage();
  const { kind, observed, resets, expired, used, status } = row;
  const name = windowLabel(kind, language);
  const value = used === undefined ? t.unknownUsage : t.usageUsed(used);
  function time(at: number, upcoming = false) {
    // Round only the visible future reset, never the deadline or observation.
    const shown = upcoming ? Math.ceil(at / 60_000) * 60_000 : at;
    const iso = new Date(at).toISOString();
    return <time dateTime={iso}>{dateTime(shown === at ? iso : new Date(shown).toISOString(), language)}</time>;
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
