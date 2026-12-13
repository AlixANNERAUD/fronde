// Around the pages of a machine that another node shows: where they are, and the way back.

import type { ReactNode } from "react";
import { useLanguage } from "../Language";
import { openedMachine } from "../model/machines";

export function PeerFrame({ children }: { children: ReactNode }) {
  const { t } = useLanguage();
  const machine = openedMachine(document.cookie);
  if (machine === undefined) return children;
  return (
    <div className="peer-frame flex h-dvh flex-col">
      <p className="shrink-0 border-b bg-accent px-4 pt-[env(safe-area-inset-top)] text-center text-sm text-accent-foreground">
        <span title={machine.name}>{t.onMachine(machine.name)}</span>{" "}
        {machine.home && (
          // Another origin: the node that shows this machine.
          <a href={`${machine.home}/connections`} className="inline-flex min-h-11 items-center underline underline-offset-2 md:min-h-9">
            {t.backToNode}
          </a>
        )}
      </p>
      <div className="min-h-0 flex-1 *:h-full!">{children}</div>
    </div>
  );
}
