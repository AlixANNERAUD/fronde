// What the background page and the page script exchange.
import type { ErrorCode } from "./protocol.ts";

export interface PageCommand {
  /** "link": the address of the download link that holds the element, for `download`. */
  action: "snapshot" | "click" | "type" | "wait" | "link";
  mode?: "text" | "accessibility";
  ref?: string;
  selector?: string;
  text?: string;
  secret?: boolean;
  submit?: boolean;
}

export type PageOutcome = { ok: true; value: Record<string, unknown> } | { ok: false; code: ErrorCode; message: string };
