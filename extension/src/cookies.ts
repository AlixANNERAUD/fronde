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

/**
 * True when the browser sends the cookie to the origin, on some path. A query by domain also gives
 * the cookies of subdomains, which the origin never receives.
 */
function receives(origin: URL, cookie: chrome.cookies.Cookie): boolean {
  if (cookie.secure && origin.protocol !== "https:") return false;
  const domain = cookie.domain.replace(/^\./, "");
  return origin.hostname === domain || (!cookie.hostOnly && origin.hostname.endsWith(`.${domain}`));
}

/** The cookies of the default store that these origins receive, on any path. */
export async function exportCookies(origins: string[]): Promise<ExportedCookie[]> {
  const found = new Map<string, ExportedCookie>();
  for (const origin of origins) {
    const parsed = new URL(origin);
    // The address gives the cookies of parent domains, the domain those of the other paths.
    const queries = [{ url: `${origin}/` }, { domain: parsed.hostname }];
    const cookies = (await Promise.all(queries.map((query) => browser.cookies.getAll(query)))).flat();
    for (const cookie of cookies.filter((cookie) => receives(parsed, cookie))) {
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
