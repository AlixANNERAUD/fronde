// The secrets that the extension typed. A page can show them again anywhere: an address, a text, a
// title, a file. So every result for the node goes through here, and so does the network record.
import { encodeBase64 } from "./protocol.ts";

export const SECRET_PLACEHOLDER = "{{fronde:secret}}";
/** A shorter start of a secret, left where a text was cut, tells too little to hide. */
const MINIMUM_PART = 4;

function escapeHtml(value: string): string {
  const entities: Record<string, string> = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  return value.replace(/[&<>"']/g, (character) => entities[character]!);
}

function encodings(value: string): string[] {
  const forms = [
    value,
    new URLSearchParams([["k", value]]).toString().slice(2),
    JSON.stringify(value).slice(1, -1),
    escapeHtml(value),
  ];
  try {
    forms.push(encodeURIComponent(value), encodeURI(value));
  } catch {
    // A lone surrogate has no percent encoding.
  }
  // Some servers write the hexadecimal digits in lower case.
  return forms.flatMap((form) => [form, form.replace(/%[0-9A-F]{2}/g, (code) => code.toLowerCase())]);
}

/** Every spelling of a secret that is looked for. */
function spellings(secret: string): string[] {
  // A password input drops line breaks, and a server can write them in either way.
  const exact = [
    secret,
    secret.replace(/[\r\n]/g, ""),
    secret.replace(/\r\n?/g, "\n"),
    secret.replace(/\r\n?|\n/g, "\r\n"),
  ];
  // A snapshot joins runs of spaces. What is then very short would hide ordinary text.
  const joined = secret.replace(/\s+/g, " ").trim();
  if (joined.length >= MINIMUM_PART) exact.push(joined);
  return exact.filter(Boolean).flatMap(encodings);
}

/** The UTF-8 bytes of `value`, one character per byte, as `atob` gives a body. */
const bytesOf = (value: string): string => atob(encodeBase64(new TextEncoder().encode(value)));

function isText(binary: string): boolean {
  try {
    new TextDecoder("utf-8", { fatal: true }).decode(Uint8Array.from(binary, (byte) => byte.charCodeAt(0)));
    return true;
  } catch {
    return false;
  }
}

/** One pass over `value`, the longest form first: a placeholder is never searched again. */
function replaceAll(value: string, forms: string[]): string {
  if (!forms.length || !value) return value;
  const pattern = forms.map((form) => form.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&")).join("|");
  return value.replace(new RegExp(pattern, "g"), () => SECRET_PLACEHOLDER);
}

/** Hides the start of a secret that ends `value`, where a cut left it. */
function trimPart(value: string, forms: string[]): string {
  let longest = 0;
  for (const form of forms) {
    for (let length = Math.min(form.length - 1, value.length); length > longest; length--) {
      if (length < MINIMUM_PART) break;
      if (value.endsWith(form.slice(0, length))) longest = length;
    }
  }
  return longest ? value.slice(0, -longest) + SECRET_PLACEHOLDER : value;
}

export class TypedSecrets {
  private readonly secrets = new Set<string>();
  /** Every spelling of every secret, the longest first. */
  private forms: string[] = [];
  private readonly changed: (secrets: string[]) => void;

  constructor(changed: (secrets: string[]) => void = () => undefined) {
    this.changed = changed;
  }

  /** Takes back the secrets of an earlier run of the background page. */
  load(secrets: string[]): void {
    for (const secret of secrets) this.secrets.add(secret);
    this.rebuild();
  }

  add(secret: string): void {
    if (!secret || this.secrets.has(secret)) return;
    this.secrets.add(secret);
    this.rebuild();
    this.changed([...this.secrets]);
  }

  /** Hides the secrets of a text. `…` ends what the page script cut. */
  text(value: string): string {
    if (!this.forms.length) return value;
    const parts = replaceAll(value, this.forms).split("…");
    return parts.map((part, index) => (index < parts.length - 1 ? trimPart(part, this.forms) : part)).join("…");
  }

  /** Hides the secrets of every string of a result, its base64 bodies included. */
  result(value: unknown): unknown {
    if (!this.forms.length) return value;
    if (typeof value === "string") return this.text(value);
    if (Array.isArray(value)) return value.map((item) => this.result(item));
    if (!value || typeof value !== "object") return value;
    const truncated = (value as { truncated?: unknown }).truncated === true;
    return Object.fromEntries(
      Object.entries(value).map(([key, item]) => {
        if (typeof item !== "string") return [key, this.result(item)];
        if (key === "body") return [key, this.body(item, truncated)];
        const text = this.text(item);
        return [key, truncated && (key === "content" || key === "text") ? trimPart(text, this.forms) : text];
      }),
    );
  }

  private body(encoded: string, truncated: boolean): string {
    let binary: string;
    try {
      binary = atob(encoded);
    } catch {
      return this.text(encoded);
    }
    let needles = this.forms.map(bytesOf);
    // A few bytes turn up by chance in an image or an archive, and a change would break the file.
    if (!isText(binary)) needles = needles.filter((needle) => needle.length >= MINIMUM_PART);
    let hidden = replaceAll(binary, needles);
    if (truncated) hidden = trimPart(hidden, needles);
    return hidden === binary ? encoded : btoa(hidden);
  }

  private rebuild(): void {
    this.forms = [...new Set([...this.secrets].flatMap(spellings))].sort((a, b) => b.length - a.length);
  }
}
