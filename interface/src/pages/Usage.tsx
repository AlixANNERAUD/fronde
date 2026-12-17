import { Badge } from "../components/primitives";
import { SettingsSection } from "../components/SettingsSection";
import { UsageWindows, useDisplayClock } from "../components/UsageWindows";
import { useLanguage } from "../Language";
import { groupLimits } from "../model/limits";
import { providerName } from "../model/settings";
import type { Usage } from "../model/usage";
import type { Status } from "../session";

type Props = { status: Status; usage: Usage | undefined };

export function UsagePage({ status, usage }: Props) {
  const { t } = useLanguage();
  const limits = status === "open" && usage ? groupLimits(usage, Date.now()) : undefined;
  useDisplayClock(limits?.nextChange);
  const notice = status !== "open" ? t[status] : !limits ? t.usagePending : limits.groups.size ? undefined
    : usage?.readings.length || usage?.accounts.length ? t.usageUnmatched : t.usageEmpty;

  return (
    <main className="min-h-0 flex-1 overflow-y-auto" tabIndex={0} aria-label={t.usageLimits}>
      <div className="settings-body">
        <p className="flex flex-wrap items-center gap-2 px-3 text-sm text-muted-foreground sm:px-4">
          <Badge variant="secondary">{t.usageNode}</Badge> {t.usageScope}
        </p>
        {notice && <p role="status" className="text-sm">{notice}</p>}
        {limits && usage && [...limits.groups].map(([id, accounts]) => {
          const provider = providerName(id);
          const source = id === "claude" || id === "codex" ? t.usageSource[id]
            : id === "agy" || id === "opencode" ? t.usageSource.unsupported : undefined;
          return (
            <SettingsSection key={id} title={provider} description={source}>
              {accounts.map(({ account, running, idle, queued, windows }) => (
                <article key={account} aria-label={account} className="flex flex-col gap-2 not-first:border-t not-first:pt-3">
                  <div className="flex flex-wrap items-center justify-between gap-1">
                    <h3 className="font-medium">{account}</h3>
                    {[running, idle, queued].every((count) => Number.isSafeInteger(count) && count >= 0) && (
                      <span className="text-xs text-muted-foreground tabular-nums">{t.accountActivity(running, idle, queued)}</span>
                    )}
                  </div>
                  <UsageWindows account={account} windows={windows} provider={provider} reserve={usage.reserve} comparison />
                </article>
              ))}
            </SettingsSection>
          );
        })}
      </div>
    </main>
  );
}
