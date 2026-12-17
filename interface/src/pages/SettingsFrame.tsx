import { useEffect, useRef, type ReactNode } from "react";
import { ArrowLeft, Gear, KeyRound, UserRound } from "../components/icons";
import { PlaceLink } from "../components/PlaceLink";
import { cn } from "../components/primitives";
import { useLanguage } from "../Language";
import type { ThreadId } from "../protocol/generated";
import type { SectionName } from "./useNodeSettings";

type Props = {
  thread: ThreadId;
  section: SectionName | "usage";
  sidebar: boolean;
  children: ReactNode;
};

/** Usage is a detail of Profile. Keep its direct return link in the compact layout. */
export function SettingsFrame({ thread, section, sidebar, children }: Props) {
  const { t } = useLanguage();
  const usage = section === "usage";
  const compact = usage && !sidebar;
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (usage) heading.current?.focus();
  }, [usage]);
  const links = [
    { view: "settings", label: t.profile, Icon: UserRound },
    { view: "connections", label: t.connections, Icon: KeyRound },
    { view: "administration", label: t.administration, Icon: Gear },
  ] as const;
  const title = usage ? t.usageLimits : section === "settings" ? t.profile : t[section];
  return (
    <div className="settings-shell h-dvh">
      <div className={cn("flex h-full flex-col", sidebar && "settings-frame")}>
        <header className="shrink-0 border-b">
          <PlaceLink place={{ view: "thread", id: thread }} className="settings-back" aria-label={t.back}>
            <ArrowLeft className="size-4 shrink-0" />
            <span className="hidden">{t.back}</span>
          </PlaceLink>
          <h1 ref={heading} tabIndex={usage ? -1 : undefined} className="settings-heading">
            <span aria-hidden="true" className="hidden items-center gap-3 text-muted-foreground">
              {t.settings} <span>/</span>
              {usage && <>{t.profile} <span>/</span></>}
            </span>
            {title}
          </h1>
          {/* Keep Profile mounted and focused as the first hello or a resize changes the other links. */}
          <div
            role={compact ? undefined : "navigation"}
            aria-label={compact ? undefined : t.settings}
            className={compact ? "settings-return" : "settings-links"}
          >
            {links.filter(({ view }) => !compact || view === "settings").map(({ view, label, Icon }) => (
              <PlaceLink
                key={view}
                place={{ view }}
                aria-current={section === view ? "page" : usage && sidebar && view === "settings" ? "location" : undefined}
                title={label}
              >
                <Icon className="hidden size-4 shrink-0" />
                <span>{label}</span>
              </PlaceLink>
            ))}
          </div>
        </header>
        {children}
      </div>
    </div>
  );
}
