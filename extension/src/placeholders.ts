// Secrets that a page sends are replaced by placeholders in the network record. The extension keeps
// the values and puts them back in a `fetch` request to the same origin, so the node can replay a
// site's private API without ever reading its tokens.
import { type HeaderList, RequestError } from "./protocol.ts";

/** A page can make up values, so the vault is bounded. The oldest value goes first. */
export const MAX_SECRETS = 200;
export const MAX_SECRET_CHARACTERS = 16 * 1024;
const MAX_NAME_CHARACTERS = 64;

/** Takes the secret values that redaction finds. */
export type Keeper = Pick<Vault, "remember">;

export class Vault {
  private readonly values: Map<string, string>;
  private readonly changed: (entries: [string, string][]) => void;

  constructor(changed: (entries: [string, string][]) => void = () => undefined) {
    this.values = new Map();
    this.changed = changed;
  }

  load(entries: [string, string][]): void {
    // A value seen since the start is newer than a stored one.
    const newer = [...this.values];
    this.values.clear();
    for (const [key, value] of [...entries, ...newer]) this.set(key, value);
  }

  remember(origin: string, name: string, value: string): void {
    const key = `${origin} ${name}`;
    if (!value || value.length > MAX_SECRET_CHARACTERS || value.includes("{{fronde:")) return;
    if (this.values.get(key) === value) return;
    this.set(key, value);
    this.changed([...this.values]);
  }

  lookup(origin: string, name: string): string | undefined {
    return this.values.get(`${origin} ${name}`);
  }

  clear(): void {
    this.values.clear();
    this.changed([]);
  }

  private set(key: string, value: string): void {
    this.values.delete(key);
    this.values.set(key, value);
    if (this.values.size > MAX_SECRETS) this.values.delete(this.values.keys().next().value!);
  }
}

// The short names count only as a whole name: "pin" is also a part of "shipping".
const SECRET_NAME = /token|secret|passw(or)?d|session|csrf|xsrf|api[-_]?key|credential|authorization|^(pass|pwd|pin|otp)$/i;
const SECRET_HEADERS = new Set(["authorization", "proxy-authorization"]);
const COOKIE_HEADERS = new Set(["cookie", "set-cookie"]);

// A JSON string member. The closing quote is optional, so a truncated body leaks nothing.
const JSON_MEMBER = /("([^"\\\n]*(?:\\.[^"\\\n]*)*)"\s*:\s*)"([^"\\]*(?:\\.[^"\\]*)*)("|\\?$)/g;
const PAIR = /(^|[?&#;])([^=&#?;\s"'<>]+)=([^&#;\s"'<>]+)/g;
const JSON_WEB_TOKEN = /eyJ[A-Za-z0-9_-]{4,}\.eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]*/g;

function nameOf(raw: string): string {
  return raw.slice(0, MAX_NAME_CHARACTERS).toLowerCase().replace(/[^a-z0-9_.-]/g, "-");
}

function decoded(value: string): string {
  try {
    return decodeURIComponent(value.replace(/\+/g, " "));
  } catch {
    return value;
  }
}

/** Two web tokens of one site must not share a name. A hash (FNV-1a) of the token tells them apart. */
function webTokenName(token: string): string {
  let hash = 0x811c9dc5;
  for (let index = 0; index < token.length; index++) hash = Math.imul(hash ^ token.charCodeAt(index), 0x01000193);
  return `jwt-${(hash >>> 0).toString(16).padStart(8, "0")}`;
}

/** Replaces a credential and keeps its scheme, such as `Bearer`. */
function hide(origin: string, name: string, value: string, vault: Keeper): string {
  if (!value || value.includes("{{fronde:")) return value;
  const [, scheme = "", credential = value] = /^((?:Bearer|Basic|Token|ApiKey)\s+)(.+)$/i.exec(value) ?? [];
  vault.remember(origin, name, credential);
  return `${scheme}{{fronde:${name}}}`;
}

/** Replaces the secrets of a URL or of a text body. */
export function redactText(origin: string, text: string, vault: Keeper): string {
  return text
    .replace(JSON_MEMBER, (whole, start: string, key: string, value: string, end: string) => {
      if (!SECRET_NAME.test(key) || !value) return whole;
      let plain = value;
      try {
        plain = JSON.parse(`"${value}"`) as string;
      } catch {
        // A truncated escape: keep the raw characters.
      }
      return `${start}"${hide(origin, nameOf(key), plain, vault)}${end === '"' ? '"' : ""}`;
    })
    .replace(PAIR, (whole, separator: string, key: string, value: string) => {
      const name = nameOf(decoded(key));
      if (!SECRET_NAME.test(name) || value.startsWith("{{fronde:")) return whole;
      return `${separator}${key}=${hide(origin, name, decoded(value), vault)}`;
    })
    .replace(JSON_WEB_TOKEN, (token) => hide(origin, webTokenName(token), token, vault));
}

export function redactHeaders(origin: string, headers: HeaderList, vault: Keeper): HeaderList {
  return headers.map(([header, value]) => {
    const name = header.toLowerCase();
    // The browser sends its own cookies, so their values are not kept at all.
    if (COOKIE_HEADERS.has(name)) return [name, "{{fronde:cookie}}"];
    // CORS headers name secrets (`allow-credentials`) without holding one.
    const secret = SECRET_HEADERS.has(name) || (SECRET_NAME.test(name) && !name.startsWith("access-control-"));
    if (secret) return [name, hide(origin, nameOf(name), value, vault)];
    return [name, redactText(origin, value, vault)];
  });
}

// Libraries percent-encode braces in URLs and form bodies, so both spellings count.
const PLACEHOLDER = /(?:\{\{|%7B%7B)fronde(?::|%3A)([a-z0-9_.-]+?)(?:\}\}|%7D%7D)/gi;

export function hasPlaceholder(text: string): boolean {
  return text.search(PLACEHOLDER) >= 0;
}

/** Puts back the values recorded for `origin`. `encode` percent-encodes them, for a URL. */
export function substitute(origin: string, text: string, vault: Vault, encode = false): string {
  return text.replace(PLACEHOLDER, (whole, name: string) => {
    const value = vault.lookup(origin, name.toLowerCase());
    if (value === undefined) {
      throw new RequestError(
        "unknown_placeholder",
        `No value is recorded for {{fronde:${name}}} at ${origin}. Open the site in a tab with "page", ` +
          "let it make its requests, then try again.",
      );
    }
    return encode || whole.startsWith("%") ? encodeURIComponent(value) : value;
  });
}
