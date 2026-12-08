// What the background page and the page script exchange.
import type { ErrorCode } from "./protocol.ts";

export interface PageCommand {
  action: "snapshot" | "click" | "type" | "wait";
  mode?: "text" | "accessibility";
  ref?: string;
  selector?: string;
  text?: string;
  submit?: boolean;
}

export type PageOutcome = { ok: true; value: Record<string, unknown> } | { ok: false; code: ErrorCode; message: string };
