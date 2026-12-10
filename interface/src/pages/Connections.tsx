import { useEffect, useState } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import type { ThreadId } from "../protocol/generated";
import { Machines } from "./Machines";

type Service = { name: string; origins: string[] };

export function Connections({ thread }: { thread: ThreadId }) {
  const [services, setServices] = useState<Service[]>();
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const controller = new AbortController();
    async function load() {
      const response = await fetch("/auth/services", { signal: controller.signal });
      if (response.redirected) {
        location.assign("/sign-in");
        return;
      }
      if (!response.ok) throw new Error("Cannot list services");
      setServices(await response.json() as Service[]);
    }
    void load().catch(() => {
      if (!controller.signal.aborted) setFailed(true);
    });
    return () => controller.abort();
  }, []);

  return (
    <div className="flex h-dvh flex-col">
      <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
        <div className="mx-auto flex h-12 max-w-3xl items-center gap-1 px-4">
          <PlaceLink place={{ view: "thread", id: thread }} className={ICON_LINK} aria-label="Retour à la conversation">
            <ArrowLeft />
          </PlaceLink>
          <h1 className="font-semibold">Mes connexions</h1>
          {/* A page of the node, not of this app: a plain link loads it. */}
          <a href="/auth/browser" className="ml-auto inline-flex min-h-11 items-center rounded-sm px-2 text-sm underline underline-offset-2 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-9">
            Navigateurs
          </a>
        </div>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-3xl px-4 py-4">
          {failed && <p role="alert">Impossible de charger les connexions.</p>}
          {!failed && !services && <p role="status">Chargement…</p>}
          {services?.length === 0 && <p>Aucun service configuré.</p>}
          {services && services.length > 0 && (
            <ul className="divide-y">
              {services.map(({ name, origins }) => (
                <li key={name} className="wrap-break-word py-3">
                  <h2 className="font-medium">{name}</h2>
                  {origins.map((origin) => (
                    <p key={origin} className="text-sm text-muted-foreground">{origin}</p>
                  ))}
                </li>
              ))}
            </ul>
          )}
          <Machines />
        </div>
      </main>
    </div>
  );
}
