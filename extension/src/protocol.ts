// The messages of PROTOCOL.md. Change both together.

export const PROTOCOL_VERSION = 3;
export const MAX_FRAME_BYTES = 16 * 1024 * 1024;
export const MAX_BODY_BYTES = 8 * 1024 * 1024;

export type HeaderList = [string, string][];

export type ErrorCode =
  | "origin_not_permitted"
  | "declined"
  | "no_such_tab"
  | "no_such_element"
  | "tab_moved"
  | "paused"
  | "timeout"
  | "unknown_placeholder"
  | "too_large"
  | "invalid_request"
  | "unsupported"
  | "failed";

export class RequestError extends Error {
  readonly code: ErrorCode;
  readonly origin: string | undefined;

  constructor(code: ErrorCode, message: string, origin?: string) {
    super(message);
    this.code = code;
    this.origin = origin;
  }
}

export interface Device {
  name: string;
  browser: "chrome" | "edge" | "firefox";
  extension_version: string;
}

export interface Credentials {
  device_id: string;
  device_token: string;
}

export type ExtensionMessage =
  | { type: "pair"; protocol: number; code: string; device: Device }
  | ({ type: "hello"; protocol: number; device: Device } & Credentials)
  | { type: "unpair" }
  | { type: "ping" }
  | { type: "result"; id: string; ok: true; value: unknown }
  | {
      type: "result";
      id: string;
      ok: false;
      error: { code: ErrorCode; message: string; origin?: string };
    };

export interface FetchRequest {
  type: "fetch";
  id: string;
  service: string;
  method: string;
  url: string;
  headers?: HeaderList;
  body?: string;
  max_response_bytes?: number;
  timeout_ms?: number;
}

export interface PermissionRequest {
  type: "permission";
  id: string;
  service: string;
  origin: string;
}

export interface SignInRequest {
  type: "sign_in";
  id: string;
  service: string;
  url: string;
  origins?: string[];
}

export interface ExportCookiesRequest {
  type: "export_cookies";
  id: string;
  service: string;
  origins: string[];
}

export type PageAction =
  | "tabs"
  | "open"
  | "navigate"
  | "close"
  | "snapshot"
  | "click"
  | "type"
  | "wait"
  | "screenshot"
  | "download";

export interface PageRequest {
  type: "page";
  id: string;
  action: PageAction;
  tab?: number;
  url?: string;
  mode?: "text" | "accessibility";
  ref?: string;
  selector?: string;
  text?: string;
  secret?: boolean;
  /** With `secret`, the only origin the value may be typed on. */
  origin?: string;
  submit?: boolean;
  timeout_ms?: number;
}

export interface TabRequest {
  type: "request_tab";
  id: string;
  /** Who asks: the title of a thread, or the name of a client. */
  from: string;
  reason: string;
}

export interface RecordsRequest {
  type: "requests";
  id: string;
  tab?: number;
  after?: number;
  limit?: number;
}

export type NodeRequest =
  | FetchRequest
  | PermissionRequest
  | SignInRequest
  | ExportCookiesRequest
  | PageRequest
  | TabRequest
  | RecordsRequest;

export type NodeMessage =
  | ({ type: "paired" } & Credentials)
  | { type: "welcome" }
  | { type: "refused"; reason: string; message?: string }
  | { type: "revoked" }
  | { type: "pong" }
  | { type: "cancel"; id: string }
  | { type: "confirm_sign_in"; id: string };

type Kind = "string" | "number" | "boolean" | "strings" | "headers";

function is(value: unknown, kind: Kind): boolean {
  if (kind === "strings") return Array.isArray(value) && value.every((v) => typeof v === "string");
  if (kind === "headers") {
    return Array.isArray(value) && value.every((v) => is(v, "strings") && (v as string[]).length === 2);
  }
  return typeof value === kind;
}

const REQUESTS: Record<NodeRequest["type"], [Record<string, Kind>, Record<string, Kind>]> = {
  // [required fields, optional fields]
  fetch: [
    { service: "string", method: "string", url: "string" },
    { headers: "headers", body: "string", max_response_bytes: "number", timeout_ms: "number" },
  ],
  permission: [{ service: "string", origin: "string" }, {}],
  sign_in: [{ service: "string", url: "string" }, { origins: "strings" }],
  export_cookies: [{ service: "string", origins: "strings" }, {}],
  page: [
    { action: "string" },
    {
      tab: "number",
      url: "string",
      mode: "string",
      ref: "string",
      selector: "string",
      text: "string",
      secret: "boolean",
      origin: "string",
      submit: "boolean",
      timeout_ms: "number",
    },
  ],
  request_tab: [{ from: "string", reason: "string" }, {}],
  requests: [{}, { tab: "number", after: "number", limit: "number" }],
};

/** Reads one frame from the node. Returns `undefined` for a frame that is not a message. */
export function parseMessage(frame: unknown): Record<string, unknown> | undefined {
  if (typeof frame !== "string") return undefined;
  try {
    const value: unknown = JSON.parse(frame);
    if (value && typeof value === "object" && !Array.isArray(value)) {
      const message = value as Record<string, unknown>;
      if (typeof message["type"] === "string") return message;
    }
  } catch {
    // Not JSON: ignored, like an unknown message.
  }
  return undefined;
}

/** Checks the fields of a message with an `id`. */
export function parseRequest(message: Record<string, unknown>): NodeRequest {
  const type = String(message["type"]);
  if (!Object.hasOwn(REQUESTS, type)) {
    throw new RequestError("unsupported", `Unknown request type "${type}": update the extension.`);
  }
  const [required, optional] = REQUESTS[type as NodeRequest["type"]];
  for (const [field, kind] of Object.entries(required)) {
    if (!is(message[field], kind)) {
      throw new RequestError("invalid_request", `Send "${field}" as ${kind}.`);
    }
  }
  for (const [field, kind] of Object.entries(optional)) {
    // `null` means absent: many serializers write it for an empty value.
    if (message[field] === null) delete message[field];
    if (message[field] !== undefined && !is(message[field], kind)) {
      throw new RequestError("invalid_request", `Send "${field}" as ${kind}, or leave it out.`);
    }
  }
  return message as unknown as NodeRequest;
}

export function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let start = 0; start < bytes.length; start += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(start, start + 0x8000));
  }
  return btoa(binary);
}

export function decodeBase64(text: string): Uint8Array<ArrayBuffer> {
  let binary: string;
  try {
    binary = atob(text);
  } catch {
    throw new RequestError("invalid_request", "Send the body as standard base64.");
  }
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index++) bytes[index] = binary.charCodeAt(index);
  return bytes;
}

function isLoopback(hostname: string): boolean {
  return hostname === "localhost" || hostname === "[::1]" || /^127(\.\d{1,3}){3}$/.test(hostname);
}

/** The WebSocket address of a node URL. Plain http is accepted only on loopback. */
export function socketUrl(nodeUrl: string): string {
  let url: URL;
  try {
    url = new URL(nodeUrl.trim());
  } catch {
    throw new Error("Adresse invalide.");
  }
  if (url.protocol !== "https:" && !(url.protocol === "http:" && isLoopback(url.hostname))) {
    throw new Error("L'adresse doit être en https, sauf sur cet ordinateur (http://127.0.0.1).");
  }
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.pathname = `${url.pathname.replace(/\/+$/, "")}/ws/browser`;
  url.search = "";
  url.hash = "";
  return url.href;
}
