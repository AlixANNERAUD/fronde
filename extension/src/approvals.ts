// The requests that wait for the person. The popup lists them.

export interface Pending {
  id: string;
  kind: "permission" | "sign_in" | "export_cookies" | "screenshot" | "tab";
  service: string;
  /** The origins that accepting allows. */
  origins: string[];
  /** The host permissions that the popup asks the browser for. */
  patterns: string[];
  url?: string;
  /** A sign-in waits twice: before the page opens, then until the person is signed in. */
  stage?: "open" | "confirm";
  /** A request for the person's tab: who asks, and why. */
  from?: string;
  reason?: string;
  /** The tab that the person gave to answer it. */
  tab?: number;
}

/**
 * `true` or `false`: what the person chose. `"cancelled"`: the node withdrew the request.
 * `undefined`: the connection dropped. Only `true` is an acceptance.
 */
export type Answer = boolean | "cancelled" | undefined;

export class Approvals {
  private readonly waiting = new Map<string, { pending: Pending; answer: (answer: Answer) => void }>();
  private readonly changed: (added?: Pending) => void;

  constructor(changed: (added?: Pending) => void) {
    this.changed = changed;
  }

  ask(pending: Pending, cancelled?: AbortSignal, confirmed?: EventTarget): Promise<Answer> {
    if (cancelled?.aborted) return Promise.resolve("cancelled");
    return new Promise((resolve) => {
      const cancel = () => this.answer(pending.id, "cancelled");
      const confirm = () => this.answer(pending.id, true);
      cancelled?.addEventListener("abort", cancel);
      confirmed?.addEventListener("confirm", confirm);
      const answer = (value: Answer) => {
        cancelled?.removeEventListener("abort", cancel);
        confirmed?.removeEventListener("confirm", confirm);
        resolve(value);
      };
      this.waiting.set(pending.id, { pending, answer });
      this.changed(pending);
    });
  }

  list(): Pending[] {
    return [...this.waiting.values()].map(({ pending }) => pending);
  }

  get(id: string): Pending | undefined {
    return this.waiting.get(id)?.pending;
  }

  answer(id: string, answer: Answer): void {
    const waiting = this.waiting.get(id);
    if (!waiting) return;
    this.waiting.delete(id);
    this.changed();
    waiting.answer(answer);
  }

  /** The connection dropped: nothing will take these answers. */
  clear(): void {
    const held = [...this.waiting.values()];
    this.waiting.clear();
    this.changed();
    // Or the requests would wait for ever.
    for (const { answer } of held) answer(undefined);
  }
}
