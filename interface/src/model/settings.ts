// The settings page: what `/auth/settings` answers (`crates/server/src/settings.rs`), the
// requests that change it, and the checks the page makes before sending.

import { HIDDEN } from "../protocol/check";
import type { WindowKind } from "../protocol/generated";
import type { Language } from "./language";
import { messages } from "./messages";
import { windowLabel } from "./usage";
import type { Routine } from "./routines";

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
  /**
   * `file` and `env` are tokens that the owner manages outside the page; `opencode` has model
   * providers.
   */
  method: "device" | "paste" | "token" | "file" | "env" | "opencode" | "none";
  /** An OpenCode account's model providers. */
  model_providers?: ModelProvider[];
  /** An OpenCode account's model for its conversations that name none. */
  model?: string;
  windows: AccountWindow[];
  sign_in?: SignIn;
};

export type ModelProvider = {
  id: string;
  /** A key stored from the page (`token`), a file or a variable, or OpenCode's sign-in. */
  method: "token" | "file" | "env" | "device";
  connected: boolean;
};

export type Schedule = {
  id: number;
  title: string;
  rule: string;
  provider: string;
  account: string | null;
  enabled: boolean;
  next_run: string | null;
  last_run: string | null;
};

export type OnRejection = "node" | "stop";

const REVIEW_BLOCKERS = [
  "delegation_disabled", "review_disabled", "no_author_choices", "no_reviewer_choices", "retries_disabled",
] as const;
export type ReviewPolicy =
  | { state: typeof REVIEW_BLOCKERS[number] }
  | { state: "threshold"; rejections_per_step: number };

export function validReviewPolicy(value: unknown): value is ReviewPolicy {
  if (!value || typeof value !== "object" || !("state" in value)) return false;
  const fields = Object.keys(value).length;
  if (value.state !== "threshold") return fields === 1 && REVIEW_BLOCKERS.some((state) => state === value.state);
  if (!("rejections_per_step" in value)) return false;
  const n = value.rejections_per_step;
  return fields === 2 && typeof n === "number" && Number.isInteger(n) && n >= 1 && n <= 255;
}

export const DELEGATED_ROLES = ["lookup", "mechanical", "implement", "hard", "review"] as const;
export type DelegatedModel = { role: typeof DELEGATED_ROLES[number]; provider: string; model: string };

/** Never lose the review form or present a partial, malformed snapshot as evidence. */
export function validDelegatedModels(value: unknown): value is DelegatedModel[] {
  const id = (text: unknown) =>
    typeof text === "string" && text.length > 0 && !/\s/u.test(text) && !HIDDEN.test(text);
  return Array.isArray(value) && value.every(
    (entry) => DELEGATED_ROLES.includes(entry?.role) && id(entry.provider) && id(entry.model),
  );
}

export type Settings = {
  /** Exact matches in the last recorded catalogs, not a selection or a promise of availability. */
  delegated_models?: DelegatedModel[];
  /** Absent if not authorized; null if this node could not read the preference. */
  on_rejection?: OnRejection | null;
  /** Startup configuration, independent of the saved choice and any edit in progress. */
  review_policy?: ReviewPolicy;
  routines?: Routine[];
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
  { id: "opencode", name: "OpenCode" },
];

/** How a model provider joins an OpenCode account: OpenCode's own sign-in, or an API key. */
export type Connection = { id: string; name: string; method: "device" | "token" };

/**
 * What the page offers to connect, the server's sign-ins first (`fronde_hub::opencode`). A
 * Claude subscription is none of them: it goes through a Claude account. Any other model
 * provider of OpenCode joins with its id and an API key.
 */
export const CONNECTIONS: Connection[] = [
  { id: "github-copilot", name: "GitHub Copilot", method: "device" },
  { id: "openai", name: "ChatGPT", method: "device" },
  { id: "xai", name: "SuperGrok", method: "device" },
  { id: "anthropic", name: "Anthropic", method: "token" },
  { id: "openai", name: "OpenAI", method: "token" },
  { id: "openrouter", name: "OpenRouter", method: "token" },
  { id: "google", name: "Google", method: "token" },
  { id: "mistral", name: "Mistral", method: "token" },
  { id: "groq", name: "Groq", method: "token" },
  { id: "deepseek", name: "DeepSeek", method: "token" },
  { id: "xai", name: "xAI", method: "token" },
];

export function modelProviderName({ id, method }: Pick<ModelProvider, "id" | "method">): string {
  const known = CONNECTIONS.filter((connection) => connection.id === id);
  const same = known.find((connection) => (connection.method === "device") === (method === "device"));
  return (same ?? known[0])?.name ?? id;
}

export function modelProviderProblem(id: string, language: Language = "fr"): string | undefined {
  if (/^[a-z0-9][a-z0-9._-]{0,63}$/.test(id)) return undefined;
  return messages[language].invalidProvider;
}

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
export function usageLine(windows: AccountWindow[], now: number, language: Language = "fr"): string | undefined {
  if (windows.length === 0) return undefined;
  return windows
    .map(({ kind, used, resets_at }) => {
      const reset = resets_at !== null && Date.parse(resets_at) <= now;
      return `${windowLabel(kind, language)} ${used === null || reset ? "?" : messages[language].percentage(used)}`;
    })
    .join(" · ");
}

export function accountNameProblem(name: string, language: Language = "fr"): string | undefined {
  if (/^[a-z][a-z0-9_]{0,63}$/.test(name)) return undefined;
  return messages[language].invalidName;
}

/** The server's shortest password (`SHORT_PASSWORD`). */
export const MIN_PASSWORD = 12;

export function passwordProblem(next: string, again: string, language: Language = "fr"): string | undefined {
  if ([...next].length < MIN_PASSWORD) {
    return messages[language].shortPassword(MIN_PASSWORD);
  }
  if (next !== again) return messages[language].differentPasswords;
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
  if (signal?.aborted || signedOut(response)) return undefined;
  if (!response.ok) throw new Error("Cannot load the settings");
  return (await response.json()) as Settings;
}

/** Sends one change; the server's French reason when it refuses it. */
export async function change(
  method: "POST" | "DELETE",
  path: string,
  body?: unknown,
  language: Language = "fr",
  signal?: AbortSignal,
): Promise<string | undefined> {
  const failed = messages[language].changeFailed;
  try {
    const response = await fetch(`${ROOT}/${path}`, {
      method,
      ...(signal ? { signal } : {}),
      ...(body === undefined
        ? {}
        : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
    });
    if (signal?.aborted || signedOut(response) || response.ok) return undefined;
    const answer = (await response.json().catch(() => ({}))) as { error?: string };
    return answer.error ?? failed;
  } catch {
    return failed;
  }
}
