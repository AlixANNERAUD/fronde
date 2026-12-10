// The settings page: what `/auth/settings` answers (`crates/server/src/settings.rs`), the
// requests that change it, and the checks the page makes before sending.

import type { WindowKind } from "../protocol/generated";
import { windowLabel } from "./usage";

export type SignIn = {
  state: "starting" | "waiting" | "done" | "failed";
  url?: string;
  code?: string;
  /** The provider gives a code to paste back in the page. */
  paste: boolean;
  message?: string;
};

export type AccountWindow = { kind: WindowKind; used: number | null; resets_at: string | null };

export type Account = {
  name: string;
  provider: string;
  default: boolean;
  signed_in: boolean;
  /** `file` and `env` are tokens that the owner manages outside the page. */
  method: "device" | "paste" | "token" | "file" | "env" | "none";
  windows: AccountWindow[];
  sign_in?: SignIn;
};

export type Schedule = {
  id: number;
  title: string;
  rule: string;
  provider: string;
  account: string | null;
  next_run: string;
  last_run: string | null;
};

export type Settings = {
  accounts: Account[];
  accounts_error?: string;
  restart_needed: boolean;
  schedules: Schedule[];
  password: { change: boolean; reason?: string };
};

export const PROVIDERS = [
  { id: "claude", name: "Claude" },
  { id: "codex", name: "Codex" },
  { id: "agy", name: "Antigravity" },
];

export function providerName(id: string): string {
  return PROVIDERS.find((provider) => provider.id === id)?.name ?? id;
}

/** Whether a sign-in goes on, so the page asks again how it goes. */
export function signingIn(settings: Settings | undefined): boolean {
  return (
    settings?.accounts.some(
      ({ sign_in }) => sign_in?.state === "starting" || sign_in?.state === "waiting",
    ) ?? false
  );
}

/** « 5 h 42 % · semaine 18 % »; a window whose reset has passed has no known use. */
export function usageLine(windows: AccountWindow[], now: number): string | undefined {
  if (windows.length === 0) return undefined;
  return windows
    .map(({ kind, used, resets_at }) => {
      const reset = resets_at !== null && Date.parse(resets_at) <= now;
      return `${windowLabel(kind)} ${used === null || reset ? "?" : `${used} %`}`;
    })
    .join(" · ");
}

export function accountNameProblem(name: string): string | undefined {
  if (/^[a-z][a-z0-9_]{0,63}$/.test(name)) return undefined;
  return "Le nom commence par une lettre minuscule, puis a des lettres, des chiffres ou des _.";
}

/** The server's shortest password (`SHORT_PASSWORD`). */
export const MIN_PASSWORD = 12;

export function passwordProblem(next: string, again: string): string | undefined {
  if ([...next].length < MIN_PASSWORD) {
    return `Le nouveau mot de passe doit avoir au moins ${MIN_PASSWORD} caractères.`;
  }
  if (next !== again) return "Les deux nouveaux mots de passe sont différents.";
  return undefined;
}

/** A response that was redirected is the sign-in page's: the session ended. */
function signedOut(response: Response): boolean {
  if (!response.redirected) return false;
  location.assign("/sign-in");
  return true;
}

const ROOT = "/auth/settings";

export async function loadSettings(signal?: AbortSignal): Promise<Settings | undefined> {
  const response = await fetch(ROOT, signal ? { signal } : {});
  if (signedOut(response)) return undefined;
  if (!response.ok) throw new Error("Cannot load the settings");
  return (await response.json()) as Settings;
}

/** Sends one change; the server's French reason when it refuses it. */
export async function change(
  method: "POST" | "DELETE",
  path: string,
  body?: unknown,
): Promise<string | undefined> {
  const failed = "Impossible pour le moment ; réessaie.";
  try {
    const response = await fetch(`${ROOT}/${path}`, {
      method,
      ...(body === undefined
        ? {}
        : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
    });
    if (signedOut(response) || response.ok) return undefined;
    const answer = (await response.json().catch(() => ({}))) as { error?: string };
    return answer.error ?? failed;
  } catch {
    return failed;
  }
}
