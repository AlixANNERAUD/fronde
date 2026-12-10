// What the popup and the background page exchange.
import type { Pending } from "./approvals.ts";
import type { Status } from "./connection.ts";
import type { Offer } from "./given_tabs.ts";
import type { Mark } from "./marks.ts";

export type PopupMessage =
  | { kind: "state" }
  // A popup that just opened, or that heard a refusal: no permission prompt waits any more.
  | { kind: "prompt_over" }
  | { kind: "pair"; nodeUrl: string; code: string }
  | { kind: "unpair" }
  // The browser's permission prompt may close the popup: the background then finishes alone.
  | { kind: "approving"; id: string; offer?: Offer }
  | { kind: "giving"; offer: Offer }
  | { kind: "answer"; id: string; accepted: boolean; offer?: Offer }
  | { kind: "give"; offer: Offer }
  | { kind: "release"; tab: number }
  | { kind: "forget_origin"; origin: string }
  | { kind: "pause"; tab: number; paused: boolean };

export interface PopupState {
  nodeUrl: string;
  paired: boolean;
  status: Status;
  error?: string;
  pending: Pending[];
  origins: string[];
  /** The tabs that Fronde owns. */
  tabs: { id: number; title: string; paused: boolean; mark?: Mark }[];
}
