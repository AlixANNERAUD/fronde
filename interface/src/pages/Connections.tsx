import { useEffect, useState } from "react";
import { useLanguage } from "../Language";
import { dateTime, type Language } from "../model/language";
import { messages } from "../model/messages";
import { Machines } from "./Machines";

type Credential = {
  origin: string;
  kind: "headers" | "browser_cookies";
  status: "kept" | "expired" | "gone";
  expires_at?: string;
  in_memory: boolean;
};

type Service = { name: string; origins: string[]; credentials?: Credential[] };

/** How long a credential lasts, in a sentence. */
function lifetime({ kind, status, expires_at, in_memory }: Credential, language: Language): string {
  const t = messages[language];
  const what = kind === "browser_cookies" ? t.browserCookies : t.credential;
  if (status === "gone") return t.gone(what);
  const at = expires_at === undefined ? undefined : dateTime(expires_at, language);
  if (status === "expired") return t.expired(what, at, kind === "browser_cookies");
  if (at === undefined) return t.noExpiry(what);
  return t.expires(what, at) + (in_memory ? t.memoryOnly : "");
}

export function Connections() {
  const { t, language } = useLanguage();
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
    <>
      <section aria-label={t.services}>
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-lg font-semibold">{t.services}</h2>
          {/* This page belongs to the node, not to the app. */}
          <a href="/auth/browser" className="inline-flex min-h-11 items-center rounded-sm px-2 text-sm underline underline-offset-2 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-9">
            {t.browsers}
          </a>
        </div>
        {failed && <p role="alert">{t.servicesFailed}</p>}
        {!failed && !services && <p role="status">{t.loading}</p>}
        {services?.length === 0 && <p>{t.noServices}</p>}
        {services && services.length > 0 && (
          <ul className="divide-y">
            {services.map(({ name, origins, credentials }) => (
              <li key={name} className="wrap-break-word py-3">
                <h3 className="font-medium">{name}</h3>
                {origins.map((origin) => (
                  <div key={origin} className="text-sm text-muted-foreground">
                    <p>{origin}</p>
                    {credentials
                      ?.filter((credential) => credential.origin === origin)
                      .map((credential) => (
                        <p key={credential.kind} className="pl-3">{lifetime(credential, language)}</p>
                      ))}
                  </div>
                ))}
              </li>
            ))}
          </ul>
        )}
      </section>
      <Machines />
    </>
  );
}
