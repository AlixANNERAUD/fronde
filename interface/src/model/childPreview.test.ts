import { afterEach, describe, expect, it } from "vitest";
import type { ServerMsg, ThreadSummary, TurnOutcome } from "../protocol/generated";
import { AT, entry, hello, summary, user } from "../test-messages";
import { Threads } from "./threads";

const parent = summary(2, "Project");
const child = summary(3, "Build", "10:00", { parent: 2 });
const handshake = hello(2, "first", 0) as Extract<ServerMsg, { type: "hello" }>;
const list = (...threads: ThreadSummary[]): ServerMsg => ({ type: "threads", threads });
// ws::chat_entry clears the answer on both replay and live delivery.
const report = (seq: number, outcome: TurnOutcome, thread = 3) =>
  entry(seq, { type: "child_ended", thread, title: "Build", outcome, summary: "" });

function start(changes: Partial<typeof handshake> = {}) {
  const model = new Threads(2);
  model.nextHello();
  model.apply({ ...handshake, ...changes });
  return model;
}

describe("child activity visible to the parent", () => {
  afterEach(() => localStorage.clear());

  it("only exposes a listed, direct child of the ready, signed-in developer stream", () => {
    const model = start({ last_seq: 2 });
    expect(model.preview(2, 3)).toBeUndefined();
    model.apply(list(parent, child, summary(4, "Other"), summary(5, "Grandchild", "10:00", { parent: 3 })));
    model.apply(report(1, "limit"));
    expect(model.preview(2, 3)).toBeUndefined();
    model.apply(user(2, "Next"));
    expect(model.preview(2, 3)?.lastTurn).toEqual({ outcome: "limit", at: AT });
    expect(model.preview(2, 2)).toBeUndefined();
    expect(model.preview(2, 4)).toBeUndefined();
    expect(model.preview(2, 5)).toBeUndefined();
    expect(model.preview(3, 5)).toBeUndefined();
    model.open(3);
    expect(model.preview(2, 3)).toBeUndefined();
  });

  it.each([{ simple: true }, { no_sign_in: true }, { user: undefined }, { log_id: "" }])(
    "does not prepare a preview for %o",
    (changes) => {
      const model = start(changes);
      model.apply(list(parent, child));
      model.apply(report(1, "done"));
      expect(model.preview(2, 3)).toBeUndefined();
    },
  );

  it("keeps just the last reported outcome and entry time from the redacted socket event", () => {
    const model = start();
    model.apply(list(parent, child));
    model.apply(report(1, "done"));
    // The truncation marker may remain on the wire, but it does not describe the preview.
    const at = "2026-11-17T10:01:00Z";
    model.apply({
      type: "entry", seq: 2, at,
      event: { type: "child_ended", thread: 3, title: "Build", outcome: "refused", summary: "", truncated: true },
    });
    model.apply(report(2, "error"));
    model.apply(report(3, "cancelled", 5));
    expect(model.preview(2, 3)?.lastTurn).toEqual({ outcome: "refused", at });
    model.apply(report(4, "archived"));
    expect(model.preview(2, 3)).toBeUndefined();
  });

  it("uses the current list after a replayed archive but drops the pre-archive result", () => {
    const model = start({ last_seq: 2 });
    model.apply(list(parent, child));
    model.apply(report(1, "error"));
    model.apply(report(2, "archived"));
    expect(model.preview(2, 3)?.child).toBe(child);
    expect(model.preview(2, 3)?.lastTurn).toBeUndefined();
  });

  it("recognizes only an already selected key during a receipt gap, without exposing metadata", () => {
    const model = start({ last_seq: 1 });
    model.apply(list(parent, child));
    expect(model.previewPending(2, 3, Symbol())).toBe(false);
    model.apply(report(1, "done"));
    const key = model.preview(2, 3)!.key;
    expect(model.previewPending(2, 3, key)).toBe(false);
    model.expectEntry(2, "first", 2);
    expect(model.preview(2, 3)).toBeUndefined();
    expect(model.previewPending(2, 3, key)).toBe(true);
    expect(model.previewPending(5, 3, key)).toBe(false);
    model.apply(user(2, "Next"));
    expect(model.previewPending(2, 3, key)).toBe(false);
    expect(model.preview(2, 3)?.key).toBe(key);
    model.expectEntry(2, "first", 4);
    model.apply(report(3, "archived"));
    expect(model.previewPending(2, 3, key)).toBe(false);
    model.apply(list(parent, child));
    expect(model.previewPending(2, 3, key)).toBe(false);
  });

  it("never revives an archived child from replay or mistakes a pending receipt for replay", () => {
    const model = start({ last_seq: 2 });
    model.apply(list(parent, { ...child, archived: true }));
    model.apply(report(1, "archived"));
    model.apply(report(2, "done"));
    expect(model.preview(2, 3)).toBeUndefined();
    model.apply(list(parent, child));
    expect(model.preview(2, 3)?.child).toBe(child);
    model.expectEntry(2, "first", 4);
    model.apply(report(3, "archived"));
    model.apply(user(4, "Next"));
    expect(model.live(2)).toBe(true);
    expect(model.preview(2, 3)).toBeUndefined();
  });

  it("retains a preview when priority changes but invalidates even a briefly removed relationship", () => {
    const model = start();
    model.apply(list(parent, child));
    model.apply(report(1, "cancelled"));
    const first = model.preview(2, 3)!;
    const busy = [5, 6, 7].map(id => summary(id, "Busy", "12:00", { parent: 2, open_requests: 1 }));
    model.apply(list(parent, { ...child, title: "New name" }, ...busy));
    expect(model.overview(2)?.children).toEqual([...busy].reverse());
    expect(model.preview(2, 3)?.key).toBe(first.key);
    expect(model.preview(2, 3)?.child.title).toBe("New name");
    expect(model.preview(2, 3)?.lastTurn?.outcome).toBe("cancelled");
    for (const message of [list(parent), list(parent, { ...child, parent: 4 }),
      list({ ...parent, archived: true }, child), list(child), list(parent, { ...child, archived: true })]) {
      const previous = model.preview(2, 3)!.key;
      model.apply(message);
      expect(model.preview(2, 3)).toBeUndefined();
      model.apply(list(parent, child));
      expect(model.preview(2, 3)?.key).not.toBe(previous);
      expect(model.preview(2, 3)?.lastTurn).toBeUndefined();
    }
  });

  it("never revives a reported turn across a reset, even when the owner, log and thread ids match", () => {
    const model = start();
    model.apply(list(parent, child));
    model.apply(report(1, "error"));
    const key = model.preview(2, 3)!.key;
    model.resetStream();
    expect(model.preview(2, 3)).toBeUndefined();
    model.nextHello();
    model.apply({ ...handshake, last_seq: 1 });
    model.apply(list(parent, child));
    expect(model.preview(2, 3)?.key).not.toBe(key);
    expect(model.preview(2, 3)?.lastTurn).toBeUndefined();
  });
});
