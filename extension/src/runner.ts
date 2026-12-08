// Runs a gateway request with the browser's cookies.
import { literalAddress } from "./force_headers.ts";
import { type Gate, originOf } from "./gate.ts";
import { hasPlaceholder, substitute, type Vault } from "./placeholders.ts";
import {
  decodeBase64,
  encodeBase64,
  type FetchRequest,
  type HeaderList,
  MAX_BODY_BYTES,
  RequestError,
} from "./protocol.ts";
import type { Redirects } from "./redirects.ts";

/** Headers that the browser controls. A node that sends them is ignored for them. */
const DROPPED = new Set([
  "accept-encoding",
  "connection",
  "content-length",
  "cookie",
  "cookie2",
  "date",
  "dnt",
  "expect",
  "host",
  "keep-alive",
  "te",
  "trailer",
  "transfer-encoding",
  "upgrade",
  "user-agent",
  "via",
]);
const DROPPED_PREFIXES = ["proxy-", "sec-", "access-control-request-"];
/** `fetch` refuses these too, but a request rule can set them. */
const FORCED = new Set(["origin", "referer"]);
/** `body` is already decoded, and the browser keeps the cookies. */
const HIDDEN_RESPONSE = new Set(["content-encoding", "content-length", "set-cookie", "transfer-encoding"]);
const DEFAULT_TIMEOUT_MS = 60_000;
const MAX_TIMEOUT_MS = 600_000;

export interface RunnerDependencies {
  fetch: typeof fetch;
  gate: Pick<Gate, "require">;
  vault: Vault;
  /** Sets headers on the extension's requests to `url` until the returned function is called. */
  forceHeaders(url: string, headers: HeaderList): Promise<() => Promise<void>>;
  watchRedirects(url: string): Redirects;
}

export interface FetchValue {
  status: number;
  url: string;
  headers: HeaderList;
  body: string;
  truncated: boolean;
}

export function splitHeaders(headers: HeaderList): { sent: HeaderList; forced: HeaderList } {
  const sent: HeaderList = [];
  const forced: HeaderList = [];
  for (const [header, value] of headers) {
    const name = header.toLowerCase();
    if (FORCED.has(name)) forced.push([name, value]);
    else if (!DROPPED.has(name) && !DROPPED_PREFIXES.some((prefix) => name.startsWith(prefix))) {
      sent.push([name, value]);
    }
  }
  return { sent, forced };
}

function requestBody(origin: string, body: string, vault: Vault): Uint8Array<ArrayBuffer> {
  const bytes = decodeBase64(body);
  if (bytes.length > MAX_BODY_BYTES) {
    throw new RequestError("too_large", `Send a body of at most ${MAX_BODY_BYTES} bytes.`);
  }
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return bytes;
  }
  return hasPlaceholder(text) ? new TextEncoder().encode(substitute(origin, text, vault)) : bytes;
}

async function readCapped(response: Response, limit: number): Promise<{ bytes: Uint8Array; truncated: boolean }> {
  const chunks: Uint8Array[] = [];
  let length = 0;
  let truncated = false;
  const reader = response.body?.getReader();
  while (reader) {
    const { done, value } = await reader.read();
    if (done) break;
    const room = limit - length;
    if (value.length > room) {
      chunks.push(value.subarray(0, room));
      length += room;
      truncated = true;
      await reader.cancel();
      break;
    }
    chunks.push(value);
    length += value.length;
  }
  const bytes = new Uint8Array(length);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.length;
  }
  return { bytes, truncated };
}

export async function runFetch(
  request: Omit<FetchRequest, "type" | "id" | "service">,
  dependencies: RunnerDependencies,
): Promise<FetchValue> {
  const { gate, vault } = dependencies;
  const origin = originOf(request.url);
  await gate.require(origin);
  const url = new URL(substitute(origin, request.url, vault, true));
  url.hash = "";
  const method = request.method.toUpperCase();
  const { sent, forced } = splitHeaders(request.headers ?? []);
  const headers = sent.map(([name, value]): [string, string] => [name, substitute(origin, value, vault)]);
  const body = request.body ? requestBody(origin, request.body, vault) : undefined;
  if (body && (method === "GET" || method === "HEAD")) {
    throw new RequestError("invalid_request", `Send no body with ${method}.`);
  }
  // A site's own pages send its origin. The extension's origin would fail many CSRF checks.
  if (method !== "GET" && method !== "HEAD" && !forced.some(([name]) => name === "origin")) {
    forced.push(["origin", origin]);
  }
  const limit = Math.max(0, Math.min(request.max_response_bytes ?? MAX_BODY_BYTES, MAX_BODY_BYTES));
  const timeout = request.timeout_ms ?? DEFAULT_TIMEOUT_MS;
  if (!Number.isInteger(timeout) || timeout < 1 || timeout > MAX_TIMEOUT_MS) {
    throw new RequestError("invalid_request", `Send a whole timeout_ms from 1 to ${MAX_TIMEOUT_MS}, or leave it out.`);
  }
  const address = forced.length ? literalAddress(url.href) : url.href;
  const release = await dependencies.forceHeaders(address, forced);
  const signal = AbortSignal.timeout(timeout);
  const redirects = dependencies.watchRedirects(address);
  try {
    const response = await dependencies.fetch(address, {
      method,
      headers,
      body: body ?? null,
      credentials: "include",
      redirect: "follow",
      cache: "no-store",
      signal,
    });
    const finalUrl = response.url || address;
    // The session rules stop a redirect to a site that is not allowed. Check the result too.
    await gate.require(originOf(finalUrl));
    const { bytes, truncated } = await readCapped(response, limit);
    return {
      status: response.status,
      url: finalUrl,
      headers: [...response.headers].filter(([name]) => !HIDDEN_RESPONSE.has(name.toLowerCase())),
      body: encodeBase64(bytes),
      truncated,
    };
  } catch (error) {
    if (error instanceof RequestError) throw error;
    if (signal.aborted) throw new RequestError("timeout", "The site did not answer in time. Raise timeout_ms.");
    const target = await redirects.target();
    // A blocked redirect: name the origin, so that the node can ask for it.
    if (target && /^https?:/.test(target)) await gate.require(originOf(target));
    throw new RequestError("failed", `The browser could not reach ${origin}: ${String(error)}. Check the address.`);
  } finally {
    redirects.stop();
    await release();
  }
}
