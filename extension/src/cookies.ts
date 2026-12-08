// The cookie export, a fallback for work while the browser is closed.
import { browser } from "./browser.ts";

export interface ExportedCookie {
  name: string;
  value: string;
  domain: string;
  path: string;
  secure: boolean;
  http_only: boolean;
  host_only: boolean;
  same_site: string;
  expires?: number;
}

/** The cookies of the default store that these origins receive, and those of their hosts' paths. */
export async function exportCookies(origins: string[]): Promise<ExportedCookie[]> {
  const found = new Map<string, ExportedCookie>();
  for (const origin of origins) {
    const queries = [{ url: `${origin}/` }, { domain: new URL(origin).hostname }];
    for (const cookie of (await Promise.all(queries.map((query) => browser.cookies.getAll(query)))).flat()) {
      const exported: ExportedCookie = {
        name: cookie.name,
        value: cookie.value,
        domain: cookie.domain,
        path: cookie.path,
        secure: cookie.secure,
        http_only: cookie.httpOnly,
        host_only: cookie.hostOnly,
        same_site: cookie.sameSite,
      };
      if (cookie.expirationDate) exported.expires = Math.floor(cookie.expirationDate);
      found.set(JSON.stringify([cookie.domain, cookie.path, cookie.name]), exported);
    }
  }
  return [...found.values()];
}
