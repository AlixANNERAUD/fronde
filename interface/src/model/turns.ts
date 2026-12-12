// The first message waits for its own reply. Only the conversation log describes its turn.

import type { Attachment, ClientMsg, Entry, TurnOutcome } from "../protocol/generated";
import type { Choice } from "./choice";

/** A retry uses the original message, not a draft the composer can change. */
export class FirstMessage {
  readonly request: Extract<ClientMsg, { type: "create" }>;
  readonly files: Attachment[];

  constructor(
    clientId: string,
    text: string,
    choice: Choice = {},
    files: Attachment[] = [],
    readonly acknowledged?: () => void,
  ) {
    this.files = files.map((file) => ({ ...file }));
    const attachments = files.length > 0 ? { attachments: files.map((file) => file.id) } : {};
    this.request = { type: "create", client_id: clientId, text, ...choice, ...attachments };
  }
}

/** An open turn can still be queued: the log does not say when the provider got the prompt. */
export type Turn = { startedAt: string } & (
  | { phase: "idle" | "open" | "waiting" | "deferred" | "held"; endedAt?: never; outcome?: never }
  | { phase: "ended"; endedAt: string; outcome: TurnOutcome }
);

export class Turns {
  /** Index zero holds rows before any turn. */
  readonly history: Turn[] = [{ phase: "idle", startedAt: "" }];
  /** Results awaiting their own turns behind the current one. */
  private wakes = 0;

  get running(): boolean {
    const phase = this.history.at(-1)?.phase;
    return phase === "open" || phase === "waiting";
  }

  /** The turn this entry belongs to, even when its end also opens the next wake. */
  apply({ at, event }: Entry): number {
    const index = this.history.length - 1;
    const current = this.history[index]!;
    switch (event.type) {
      case "user":
        this.history.push({ phase: "open", startedAt: at });
        break;
      case "child_ended":
        if (event.outcome === "archived") break;
        if (this.running) this.wakes += 1;
        else this.history.push({ phase: "waiting", startedAt: at });
        break;
      case "proposal_review":
        // A review can go ahead of a wake that has not given its prompt.
        if (current.phase === "waiting") {
          current.phase = "deferred";
          this.wakes += 1;
        }
        this.history.push({ phase: "open", startedAt: at });
        break;
      case "woken":
        if (current.phase === "waiting") current.phase = "open";
        break;
      case "wakes_held":
        this.wakes = 0;
        if (current.phase === "waiting") current.phase = "held";
        break;
      case "turn_ended":
        if (this.running) {
          this.history[index] = {
            phase: "ended",
            startedAt: current.startedAt,
            endedAt: at,
            outcome: event.outcome,
          };
        }
        if (this.wakes > 0) {
          this.wakes -= 1;
          this.history.push({ phase: "waiting", startedAt: at });
        }
        return index;
    }
    return this.history.length - 1;
  }
}
