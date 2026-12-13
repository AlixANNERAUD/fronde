// The task binding comes from the signed-in node. Only the owner's button requests public data
// from GitHub. Never follow URLs supplied by a checkout, pull request or check provider.
import type { ThreadId } from "../protocol/generated";

export type Project = { github: string; branch: string; binding?: string };
export type Pull = {
  number: number;
  title: string;
  base: string;
  draft: boolean;
  sha: string;
  references: number[];
};
export type Result<T> = { data: T } | { error: string };

const PROJECT_BYTES = 16 * 1024;
const GITHUB_BYTES = 4 * 1024 * 1024;
const PAGE_SIZE = 100;

class TooLarge extends Error {}

async function readJson(response: Response, maxBytes: number): Promise<unknown> {
  const reader = response.body?.getReader();
  if (!reader) throw new Error("Missing JSON body");
  const decoder = new TextDecoder("utf-8", { fatal: true });
  const chunks: string[] = [];
  let size = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) return JSON.parse(chunks.join("") + decoder.decode()) as unknown;
      // Count decoded HTTP body bytes, even when Content-Length is missing or describes a compressed body.
      size += value.byteLength;
      if (size > maxBytes) throw new TooLarge();
      chunks.push(decoder.decode(value, { stream: true }));
    }
  } catch (error) {
    void reader.cancel().catch(() => undefined);
    throw error;
  } finally {
    reader.releaseLock();
  }
}

function githubSlug(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 140) return false;
  const [owner, repo, extra] = value.split("/");
  // Same grammar as the owner's `fronde project add --github`.
  return (
    extra === undefined &&
    !!owner &&
    owner.length <= 39 &&
    !/[^a-z0-9-]/i.test(owner) &&
    !owner.startsWith("-") &&
    !owner.endsWith("-") &&
    !owner.includes("--") &&
    !!repo &&
    repo.length <= 100 &&
    !/[^a-z0-9_.-]/i.test(repo) &&
    repo !== "." &&
    repo !== ".."
  );
}

function taskBranch(thread: ThreadId, value: unknown): value is string {
  const prefix = `fronde/${thread}-`;
  return (
    typeof value === "string" &&
    value.length === prefix.length + 8 &&
    value.startsWith(prefix) &&
    /^[a-f0-9]{8}$/.test(value.slice(prefix.length))
  );
}

export async function taskProject(thread: ThreadId, signal: AbortSignal): Promise<Result<Project>> {
  try {
    const response = await fetch(`/ws/projects/${thread}`, {
      signal: AbortSignal.any([signal, AbortSignal.timeout(10_000)]),
      redirect: "error",
      cache: "no-store",
    });
    if (!response.ok) void response.body?.cancel().catch(() => undefined);
    if (response.status === 404) {
      return { error: "Aucune tâche Git liée à cette conversation. Ouvre la conversation créée par fronde project task." };
    }
    if (response.status === 401) return { error: "Session expirée. Reconnecte-toi à Fronde." };
    if (!response.ok) return { error: "Impossible de lire le projet de cette conversation." };
    const { github, branch, project, base, base_commit } = (await readJson(response, PROJECT_BYTES)) as Record<string, unknown>;
    if (github === null) {
      return { error: "Ce projet n’indique aucun dépôt GitHub. Configure-le avec --github owner/repo." };
    }
    if (!githubSlug(github) || !taskBranch(thread, branch)) {
      return { error: "Nom de dépôt ou de branche invalide. Vérifie le projet Git." };
    }
    // The local task identity never goes to GitHub. An incomplete binding cannot restore a reading.
    const binding = typeof project === "string" && project && typeof base === "string" && base && commitId(base_commit)
      ? JSON.stringify([project, github, branch, base, base_commit]) : undefined;
    return { data: { github, branch, binding } };
  } catch (error) {
    if (error instanceof TooLarge) return { error: "Métadonnées du projet trop volumineuses." };
    return { error: "Le projet est indisponible. Vérifie la connexion au nœud." };
  }
}

export function searchLink({ github, branch }: Project): string {
  const query = new URLSearchParams({ q: `is:pr is:open head:${branch}` });
  return `https://github.com/${github}/pulls?${query}`;
}

function refusal(response: Response): string {
  if (response.status === 429 || (response.status === 403 && response.headers.get("x-ratelimit-remaining") === "0")) {
    return "La limite de requêtes publiques est atteinte. Réessaie plus tard.";
  }
  switch (response.status) {
    case 401: return "GitHub demande une authentification. Ouvre le dépôt sur GitHub.";
    case 403: return "GitHub a refusé la consultation. Vérifie tes droits sur GitHub.";
    case 404: return "Dépôt introuvable ou privé. Ouvre-le sur GitHub avec ton compte.";
    default: return "GitHub n’a pas pu répondre. Réessaie plus tard.";
  }
}

type Page<T> = { items: T[]; incomplete: boolean };

function page<I, T>(rows: I[], select: (row: I) => T | undefined, total?: number): Page<T> {
  if (!Array.isArray(rows)) throw new Error("Missing result list");
  const items: T[] = [];
  for (const row of rows.slice(0, PAGE_SIZE)) {
    const item = select(row);
    if (item !== undefined) items.push(item);
  }
  return { items, incomplete: rows.length > PAGE_SIZE || (typeof total === "number" && total > rows.length) };
}

async function read<T>(
  project: Project,
  path: string,
  signal: AbortSignal,
  parse: (body: unknown) => Page<T>,
): Promise<Result<Page<T>>> {
  try {
    const response = await fetch(`https://api.github.com/repos/${project.github}/${path}`, {
      method: "GET",
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: "error",
      cache: "no-store",
      headers: { Accept: "application/vnd.github+json" },
      signal: AbortSignal.any([signal, AbortSignal.timeout(15_000)]),
    });
    if (!response.ok) {
      void response.body?.cancel().catch(() => undefined);
      return { error: refusal(response) };
    }
    const data = parse(await readJson(response, GITHUB_BYTES));
    if (response.headers.get("link")?.includes('rel="next"')) data.incomplete = true;
    return { data };
  } catch (error) {
    if (error instanceof TooLarge) return { error: "Réponse GitHub trop volumineuse. Consulte-la sur GitHub." };
    return { error: "Réponse GitHub indisponible ou invalide. Réessaie plus tard." };
  }
}

function label(text: string): string {
  return text.replace(/[\p{Cc}\p{Cf}]/gu, "").slice(0, 256);
}

type Ref = { ref: string; repo: { full_name: string } | null };
type GitHubPull = {
  number: number;
  title: string;
  body?: string | null;
  draft?: boolean;
  state: string;
  head: Ref & { sha: string };
  base: Ref;
};

// Only bare #123 references, not cross-repository names or links supplied by the author.
function references(text: string): number[] {
  const found = new Set<number>();
  for (const match of text.matchAll(/(?:^|[\s([,:;])#([1-9]\d{0,14})\b/g)) {
    found.add(Number(match[1]));
    if (found.size === 10) break;
  }
  return [...found];
}

export function openPulls(project: Project, signal: AbortSignal): Promise<Result<Page<Pull>>> {
  const { github, branch } = project;
  const query = new URLSearchParams({
    state: "open",
    head: `${github.split("/")[0]}:${branch}`,
    per_page: PAGE_SIZE.toString(),
  });
  const here = (ref: Ref) => ref.repo?.full_name.toLowerCase() === github.toLowerCase();
  return read(project, `pulls?${query}`, signal, body =>
    page(body as GitHubPull[], ({ number, title, draft, state, head, base, body: description }) => {
      if (state !== "open" || head.ref !== branch || !here(head) || !here(base)) return undefined;
      if (!Number.isSafeInteger(number) || number <= 0 || !commitId(head.sha)) {
        throw new Error("Invalid pull request target");
      }
      return {
        number,
        title: label(title),
        base: label(base.ref),
        draft: draft === true,
        sha: head.sha,
        references: references(`${title} ${description ?? ""}`),
      };
    }),
  );
}

function commitId(value: unknown): value is string {
  return typeof value === "string" && value.length === 40 && /^[a-f0-9]+$/i.test(value);
}

type Run = { name: string; status: unknown; head_sha: unknown; conclusion: unknown };
type Context = { context: string; state: unknown };
type GitHubReview = { id: number; user: { login: string } | null; state: unknown; commit_id: unknown };

const activeRuns = new Set(["queued", "requested", "pending", "waiting", "in_progress"]);
const conclusions = new Set([
  "success", "failure", "cancelled", "timed_out", "action_required",
  "skipped", "neutral", "stale", "startup_failure",
]);
const commitStatuses = new Set(["success", "error", "failure", "pending"]);
const reviewStates = new Set(["APPROVED", "CHANGES_REQUESTED", "COMMENTED", "DISMISSED", "PENDING"]);

function known(value: unknown, states: ReadonlySet<string>): string {
  return typeof value === "string" && states.has(value) ? value : "";
}

type Check = { name: string; state: string };
type Review = { id: number; author: string; state: string; current: boolean };
export type Details = {
  runs: Result<Page<Check>>;
  statuses: Result<Page<Check>>;
  reviews: Result<Page<Review>>;
};

// Check runs and status contexts are separate GitHub APIs. Both must name the SHA the PR reported,
// not a branch that may already have moved. One failed request must not hide the other results.
export async function details(project: Project, pull: Pull, signal: AbortSignal): Promise<Details> {
  const commit = `commits/${pull.sha}`;
  const [runs, statuses, reviews] = await Promise.all([
    read(project, `${commit}/check-runs?filter=latest&per_page=${PAGE_SIZE}`, signal, body => {
      const { check_runs, total_count } = body as { check_runs: Run[]; total_count: number };
      return page(check_runs, run => {
        if (run.head_sha !== pull.sha) throw new Error("Wrong check revision");
        const state = run.status === "completed"
          ? known(run.conclusion, conclusions)
          : run.conclusion === null ? known(run.status, activeRuns) : "";
        return { name: label(run.name), state };
      }, total_count);
    }),
    read(project, `${commit}/status?per_page=${PAGE_SIZE}`, signal, body => {
      const { sha, statuses, total_count } = body as { sha: string; statuses: Context[]; total_count: number };
      if (sha !== pull.sha) throw new Error("Wrong status revision");
      return page(statuses, status => ({ name: label(status.context), state: known(status.state, commitStatuses) }), total_count);
    }),
    read(project, `pulls/${pull.number}/reviews?per_page=${PAGE_SIZE}`, signal, body => {
      const parsed = page(body as GitHubReview[], review => {
        if (!Number.isSafeInteger(review.id) || review.id <= 0) throw new Error("Invalid review");
        const revision = commitId(review.commit_id);
        return {
          id: review.id,
          author: review.user ? label(review.user.login) : "Compte supprimé",
          state: revision || review.state === "PENDING" ? known(review.state, reviewStates) : "",
          current: review.commit_id === pull.sha,
        };
      });
      parsed.items.reverse();
      return parsed;
    }),
  ]);
  return { runs, statuses, reviews };
}
