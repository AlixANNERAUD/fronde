// Carries out one request of the node.
import type { RequestSignals } from "./connection.ts";
import type { Approvals, Pending } from "./approvals.ts";
import type { ExportedCookie } from "./cookies.ts";
import { type Gate, hostPattern, originOf } from "./gate.ts";
import { type NodeRequest, type PageRequest, RequestError } from "./protocol.ts";
import type { RecordStore } from "./records.ts";
import { runFetch, type RunnerDependencies } from "./runner.ts";

export interface RequestDependencies {
  gate: Gate;
  approvals: Approvals;
  runner: RunnerDependencies;
  records: RecordStore;
  exportCookies(origins: string[]): Promise<ExportedCookie[]>;
  page(request: PageRequest): Promise<unknown>;
  /** Opens the sign-in page in the Fronde window, without recording it. */
  openSignIn(url: string): Promise<number>;
  signedIn(tab: number): Promise<{ tab: number; url: string }>;
  /** The tab that the person gave, as the node sees it. */
  handedTab(tab: number): Promise<{ tab: number; url: string; title: string }>;
  /** Throws for a tab that the owner paused. */
  refusePaused(tab: number): void;
}

const declined = (): RequestError => new RequestError("declined", "The person refused. Do not ask again unless they want it.");

function pending(id: string, kind: Pending["kind"], service: string, urls: string[]): Pending {
  const origins = [...new Set(urls.map(originOf))];
  return { id, kind, service, origins, patterns: [...new Set(origins.map(hostPattern))] };
}

export async function handleRequest(
  request: NodeRequest,
  dependencies: RequestDependencies,
  signals?: RequestSignals,
): Promise<unknown> {
  const { gate, approvals } = dependencies;
  switch (request.type) {
    case "fetch":
      return runFetch(request, dependencies.runner);
    case "permission": {
      const item = pending(request.id, "permission", request.service, [request.origin]);
      if (!(await gate.allows(item.origins[0]!)) && (await approvals.ask(item, signals?.cancelled)) !== true) throw declined();
      return { granted: true };
    }
    case "sign_in": {
      const urls = [request.url, ...(request.origins ?? [])];
      const item = pending(request.id, "sign_in", request.service, urls);
      item.url = request.url;
      if ((await approvals.ask({ ...item, stage: "open" }, signals?.cancelled)) !== true) throw declined();
      if (signals?.cancelled.aborted) throw declined();
      const tab = await dependencies.openSignIn(request.url);
      const answer = await approvals.ask(
        { ...item, patterns: [], stage: "confirm" },
        signals?.cancelled,
        signals?.confirmed,
      );
      if (answer !== true || signals?.cancelled.aborted) throw declined();
      return dependencies.signedIn(tab);
    }
    case "export_cookies": {
      const item = pending(request.id, "export_cookies", request.service, request.origins);
      if (!item.origins.length) throw new RequestError("invalid_request", 'Send at least one origin in "origins".');
      // Each export needs a click, even for origins that are already allowed.
      if ((await approvals.ask(item, signals?.cancelled)) !== true) throw declined();
      return { cookies: await dependencies.exportCookies(item.origins) };
    }
    case "request_tab": {
      const { id, from, reason } = request;
      const item: Pending = { id, kind: "tab", service: "", origins: [], patterns: [], from, reason };
      // The popup puts the given tab in the request before it accepts it.
      if ((await approvals.ask(item, signals?.cancelled)) !== true || item.tab === undefined) throw declined();
      return dependencies.handedTab(item.tab);
    }
    case "page":
      return dependencies.page(request);
    case "requests":
      if (request.tab !== undefined) dependencies.refusePaused(request.tab);
      return dependencies.records.query(request.tab, request.after ?? 0, request.limit ?? 100);
  }
}
