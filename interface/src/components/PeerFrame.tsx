// Around the pages of a machine that another node shows: where they are, and the way back.

import type { ReactNode } from "react";
import { useLanguage } from "../Language";
import { openedMachine } from "../model/machines";

export function PeerFrame({ children }: { children: ReactNode }) {
  const machine = openedMachine(document.cookie);
  return machine ? <MachineFrame peer={machine}>{children}</MachineFrame> : children;
}

export function MachineFrame({ peer, children }: { peer?: ReturnType<typeof openedMachine>; children: ReactNode }) {
  const { t } = useLanguage();
  return (
    <div className="peer-frame flex h-dvh flex-col">
      <p className="shrink-0 border-b bg-accent px-4 pt-[env(safe-area-inset-top)] text-center text-sm text-accent-foreground">
        <span title={peer?.name}>{peer ? t.onMachine(peer.name) : t.onThisNode}</span>{" "}
        {peer?.home && (
          // Another origin: the node that shows this machine.
          <a href={`${peer.home}/connections`} className="inline-flex min-h-11 items-center underline underline-offset-2 md:min-h-9">
            {t.backToNode}
          </a>
        )}
      </p>
      <div className="min-h-0 flex-1 *:h-full!">{children}</div>
    </div>
  );
}
