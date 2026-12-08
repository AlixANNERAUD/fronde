// Which origins the extension may act on. The browser's host permission alone is not enough: the
// permission for screenshots covers all sites, and the person approved only some of them.
import { RequestError } from "./protocol.ts";

export function originOf(url: string): string {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    throw new RequestError("invalid_request", `Send an absolute http or https address, not "${url}".`);
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new RequestError("invalid_request", `Send an http or https address, not "${parsed.protocol}".`);
  }
  return parsed.origin;
}

/** The match pattern of an origin's host. Match patterns carry no port. */
export function hostPattern(origin: string): string {
  const url = new URL(origin);
  return `${url.protocol}//${url.hostname}/*`;
}

export interface GateStore {
  load(): Promise<string[]>;
  save(origins: string[]): Promise<void>;
  /** True when the browser holds the host permission for this pattern. */
  contains(pattern: string): Promise<boolean>;
  /** Takes the origins in force each time they can have changed. */
  enforce?(origins: string[]): Promise<void>;
}

export class Gate {
  private readonly store: GateStore;
  // The origins in force: approved, with the browser's permission. Event listeners cannot wait.
  private current = new Set<string>();
  // Changes run one after the other: two approvals at once must both be kept.
  private changes: Promise<unknown> = Promise.resolve();

  constructor(store: GateStore) {
    this.store = store;
  }

  async approved(): Promise<string[]> {
    await this.changes;
    return this.store.load();
  }

  approve(origin: string): Promise<void> {
    return this.change((origins) => [...new Set([...origins, origin])].sort());
  }

  forget(origin: string): Promise<void> {
    return this.change((origins) => origins.filter((other) => other !== origin));
  }

  clear(): Promise<void> {
    return this.change(() => []);
  }

  /** Reads the origins again: the person can take a host permission away in the browser. */
  sync(): Promise<void> {
    return this.change((origins) => origins);
  }

  async allows(origin: string): Promise<boolean> {
    return (await this.approved()).includes(origin) && this.store.contains(hostPattern(origin));
  }

  /** True when the origin of `url` is in force, as of the last change or `sync`. */
  holds(url: string): boolean {
    return URL.canParse(url) && this.current.has(new URL(url).origin);
  }

  async require(origin: string): Promise<void> {
    if (!(await this.allows(origin))) {
      throw new RequestError(
        "origin_not_permitted",
        `The person did not allow ${origin}. Send a "permission" request for it, then try again.`,
        origin,
      );
    }
  }

  private change(edit: (origins: string[]) => string[]): Promise<void> {
    const next = this.changes.then(async () => {
      const origins = edit(await this.store.load());
      await this.store.save(origins);
      const permitted = await Promise.all(origins.map((origin) => this.store.contains(hostPattern(origin))));
      this.current = new Set(origins.filter((_, index) => permitted[index]));
      await this.store.enforce?.([...this.current]);
    });
    this.changes = next.catch(() => undefined);
    return next;
  }
}
