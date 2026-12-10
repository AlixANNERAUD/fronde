import { useEffect, useState } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import type { ThreadId } from "../protocol/generated";
import { Machines } from "./Machines";

type Credential = {
  origin: string;
  kind: "headers" | "browser_cookies";
  status: "kept" | "expired" | "gone";
  expires_at?: string;
  in_memory: boolean;
};

type Service = { name: string; origins: string[]; credentials?: Credential[] };

const when = new Intl.DateTimeFormat("fr-FR", { dateStyle: "medium", timeStyle: "short" });

/** How long a credential lasts, in a sentence. */
function lifetime({ kind, status, expires_at, in_memory }: Credential): string {
  const what = kind === "browser_cookies" ? "Cookies du navigateur" : "Identifiant";
  const at = expires_at === undefined ? undefined : when.format(new Date(expires_at));
  if (status === "gone") return `${what} : perdu au redémarrage, à ressaisir`;
  if (status === "expired") return `${what} : expiré le ${at}, à ressaisir`;
  if (at === undefined) return `${what} : sans expiration`;
  return `${what} : expire le ${at}${in_memory ? ", en mémoire seulement" : ""}`;
}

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
              {services.map(({ name, origins, credentials }) => (
                <li key={name} className="wrap-break-word py-3">
                  <h2 className="font-medium">{name}</h2>
                  {origins.map((origin) => (
                    <div key={origin} className="text-sm text-muted-foreground">
                      <p>{origin}</p>
                      {credentials
                        ?.filter((credential) => credential.origin === origin)
                        .map((credential) => (
                          <p key={credential.kind} className="pl-3">{lifetime(credential)}</p>
                        ))}
                    </div>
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
