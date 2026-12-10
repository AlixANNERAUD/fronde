// The server's messages, as the tests write them.

import type { Event, ServerMsg, ThreadSummary } from "./protocol/generated";

export const AT = "2026-11-17T10:00:00Z";

export function entry(seq: number, event: Event, at = AT): ServerMsg {
  return { type: "entry", seq, at, event };
}

export function user(seq: number, text: string, by?: string): ServerMsg {
  return entry(seq, { type: "user", text, by });
}

export function assistant(seq: number, text: string): ServerMsg {
  return entry(seq, { type: "assistant", text });
}

export function ended(seq: number, outcome: "done" | "cancelled" | "refused" | "limit" | "error" = "done"): ServerMsg {
  return entry(seq, { type: "turn_ended", outcome });
}

export function hello(thread: number, log_id: string, last_seq: number): ServerMsg {
  return { type: "hello", log_id, last_seq, user: "alix", thread };
}

export function summary(
  id: number,
  title: string,
  updated = "10:00",
  more: Partial<ThreadSummary> = {},
): ThreadSummary {
  return {
    id,
    title,
    status: "idle",
    open_requests: 0,
    updated_at: `2026-11-17T${updated}:00Z`,
    provider: "claude",
    ...more,
  };
}
