// What the popup and the background page exchange.
import type { Pending } from "./approvals.ts";
import type { Status } from "./connection.ts";
import type { Mark } from "./marks.ts";

export type PopupMessage =
  | { kind: "state" }
  | { kind: "pair"; nodeUrl: string; code: string }
  | { kind: "unpair" }
  | { kind: "approving"; id: string }
  | { kind: "answer"; id: string; accepted: boolean }
  | { kind: "forget_origin"; origin: string }
  | { kind: "pause"; tab: number; paused: boolean };

export interface PopupState {
  nodeUrl: string;
  paired: boolean;
  status: Status;
  error?: string;
  pending: Pending[];
  origins: string[];
  /** The tabs that Fronde opened. */
  tabs: { id: number; title: string; paused: boolean; mark?: Mark }[];
}
