import type { Entry, ThreadId, ThreadSummary, TurnOutcome } from "../protocol/generated";

type ReportedTurn = { outcome: Exclude<TurnOutcome, "archived">; at: string };
export type ChildPreview = { key: symbol; child: ThreadSummary; lastTurn?: ReportedTurn };

/** One parent's current hello only. No history from a previously opened chat. */
export class ChildPreviews {
  private items = new Map<ThreadId, ChildPreview>();

  constructor(private readonly parent: ThreadId, private readonly replayThrough: number) {}

  get(id: ThreadId) {
    return this.items.get(id);
  }

  list(threads: ThreadSummary[]) {
    const previous = this.items;
    this.items = new Map();
    if (!threads.some(thread => thread.id === this.parent && !thread.archived)) return;
    for (const child of threads) {
      if (child.parent !== this.parent || child.id === this.parent || child.archived) continue;
      // Reordering preserves a tab. Even a brief absence retires its key before the next draw.
      const old = previous.get(child.id);
      this.items.set(child.id, { key: old?.key ?? Symbol(), child, lastTurn: old?.lastTurn });
    }
  }

  receive({ event, at, seq }: Entry) {
    if (event.type !== "child_ended") return;
    const preview = this.items.get(event.thread);
    if (!preview) return;
    if (event.outcome === "archived") {
      // The list sent before replay already reflects any restore. Forget earlier
      // turns, but retire a listed child only for an archive after this hello.
      if (seq <= this.replayThrough) this.items.set(event.thread, { key: Symbol(), child: preview.child });
      else this.items.delete(event.thread);
      return;
    }
    // The parent socket reports the end of a turn, not the sub-agent's answer.
    this.items.set(event.thread, { ...preview, lastTurn: { outcome: event.outcome, at } });
  }
}
