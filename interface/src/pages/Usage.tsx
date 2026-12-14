import { useEffect, useRef } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Badge, buttonClass, Card, CardContent, CardHeader } from "../components/primitives";
import { UsageWindows, useDisplayClock } from "../components/UsageWindows";
import { useLanguage } from "../Language";
import { groupLimits } from "../model/limits";
import { providerName } from "../model/settings";
import type { Usage } from "../model/usage";
import type { ThreadId } from "../protocol/generated";
import type { Status } from "../session";

type Props = { thread: ThreadId; status: Status; usage: Usage | undefined };

export function UsagePage({ thread, status, usage }: Props) {
  const { t } = useLanguage();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => heading.current?.focus(), []);
  const limits = status === "open" && usage ? groupLimits(usage, Date.now()) : undefined;
  useDisplayClock(limits?.nextChange);
  const notice = status !== "open" ? t[status] : !limits ? t.usagePending : limits.groups.size ? undefined
    : usage?.readings.length || usage?.accounts.length ? t.usageUnmatched : t.usageEmpty;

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
          {limits && usage && [...limits.groups].map(([id, accounts]) => {
            const provider = providerName(id);
            const source = id === "claude" || id === "codex" ? t.usageSource[id]
              : id === "agy" || id === "opencode" ? t.usageSource.unsupported : undefined;
            return (
              <section key={id} aria-label={provider} className="flex flex-col gap-3">
                <div>
                  <h2 className="text-lg font-semibold">{provider}</h2>
                  {source && <p className="text-sm text-muted-foreground">{source}</p>}
                </div>
                {accounts.map(({ account, running, idle, queued, windows }) => (
                  <article key={account} aria-label={account}>
                    <Card>
                      <CardHeader className="justify-between gap-y-1">
                        <h3 className="text-base font-medium text-foreground">{account}</h3>
                        {[running, idle, queued].every((count) => Number.isSafeInteger(count) && count >= 0) && (
                          <span className="tabular-nums">{t.accountActivity(running, idle, queued)}</span>
                        )}
                      </CardHeader>
                      <CardContent>
                        <UsageWindows account={account} windows={windows} provider={provider} reserve={usage.reserve} comparison />
                      </CardContent>
                    </Card>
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
