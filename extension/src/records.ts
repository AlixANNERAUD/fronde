// The network record of the tabs that the extension drives. Secrets are replaced when a request is
// stored, so the record never holds them.
import { type Keeper, redactHeaders, redactText, type Vault } from "./placeholders.ts";
import type { HeaderList } from "./protocol.ts";

export const MAX_RECORDS = 500;
export const MAX_RECORDED_CHARACTERS = 256 * 1024;
/** The whole record: 500 requests with long bodies would take hundreds of megabytes. */
export const MAX_TOTAL_CHARACTERS = 16 * 1024 * 1024;
/** One `requests` answer stays well under the frame limit. */
const MAX_ANSWER_CHARACTERS = 6 * 1024 * 1024;
const MAX_TYPED_SECRETS = 200;
const MIN_SECRET_LENGTH = 4;
/** Redacts and keeps no value. */
const DISCARD: Keeper = { remember: () => undefined };

export interface Body {
  text: string;
  truncated: boolean;
}

export interface Entry {
  seq: number;
  tab: number;
  time: number;
  method: string;
  url: string;
  request_headers: HeaderList;
  request_body?: Body;
  status?: number;
  response_headers?: HeaderList;
  response_body?: Body;
}

/** What the script in the page's main world saw. */
export interface PageReport {
  method: string;
  url: string;
  request_headers: HeaderList;
  request_body?: string;
  status: number;
  response_headers: HeaderList;
  response_body?: string;
  /** The page script cut the body before it sent it. */
  response_truncated?: boolean;
}

interface Kept {
  entry: Entry;
  /** The address before redaction, to match a page report with its request. */
  address: string;
  requestId?: string;
  reported: boolean;
  size: number;
}

export class RecordStore {
  private kept: Kept[] = [];
  private seq = 0;
  private total = 0;
  private readonly vault: Vault;
  private typedSecrets: string[] = [];

  constructor(vault: Vault) {
    this.vault = vault;
  }

  /** Remembers a typed secret in memory so future records replace it before storing or sending. */
  redactSecret(secret: string): void {
    if (secret.length < MIN_SECRET_LENGTH) return;
    const candidates = new Set<string>([
      secret,
      encodeURIComponent(secret),
      new URLSearchParams([["k", secret]]).toString().slice(2),
      JSON.stringify(secret).slice(1, -1),
    ]);
    for (const candidate of candidates) {
      if (candidate.length < MIN_SECRET_LENGTH) continue;
      const existing = this.typedSecrets.indexOf(candidate);
      if (existing >= 0) this.typedSecrets.splice(existing, 1);
      this.typedSecrets.push(candidate);
      if (this.typedSecrets.length > MAX_TYPED_SECRETS) this.typedSecrets.shift();
    }
  }

  begin(
    requestId: string | undefined,
    tab: number,
    method: string,
    url: string,
    body?: string,
    keeper: Keeper = this.vault,
  ): void {
    const origin = new URL(url).origin;
    const entry: Entry = {
      seq: ++this.seq,
      tab,
      time: Date.now(),
      method: method.toUpperCase(),
      url: this.text(origin, url, keeper),
      request_headers: [],
    };
    if (body) entry.request_body = this.body(origin, body, keeper);
    const kept: Kept = { entry, address: url, reported: false, size: 0 };
    if (requestId !== undefined) kept.requestId = requestId;
    this.kept.push(kept);
    this.measure(kept);
  }

  requestHeaders(requestId: string, headers: HeaderList): void {
    const kept = this.find(requestId);
    if (!kept) return;
    kept.entry.request_headers = this.headers(new URL(kept.address).origin, headers, this.vault);
    this.measure(kept);
  }

  response(requestId: string, status: number, headers: HeaderList): void {
    const kept = this.find(requestId);
    if (!kept) return;
    kept.entry.status = status;
    kept.entry.response_headers = this.headers(new URL(kept.address).origin, headers, this.vault);
    this.measure(kept);
  }

  /**
   * Adds what the page saw to the matching request, or records it: `webRequest` only sees allowed
   * origins. A page can post any report. So a value of a report fills a placeholder only when
   * `webRequest` saw the same request and the request goes to `page`, the origin of the reporting
   * page: a page must not choose what is sent to another site. Headers come from `webRequest` only.
   */
  report(tab: number, report: PageReport, page: string): void {
    const method = report.method.toUpperCase();
    const matches = (kept: Kept): boolean =>
      !kept.reported && kept.entry.tab === tab && kept.entry.method === method && kept.address === report.url;
    let kept = this.kept.find(matches);
    const origin = new URL(report.url).origin;
    const keeper = kept && origin === page ? this.vault : DISCARD;
    if (!kept) {
      this.begin(undefined, tab, method, report.url, undefined, DISCARD);
      kept = this.kept.at(-1)!;
    }
    kept.reported = true;
    const { entry } = kept;
    if (!entry.request_headers.length) {
      entry.request_headers = this.headers(origin, report.request_headers, DISCARD);
    }
    if (!entry.request_body && report.request_body) {
      entry.request_body = this.body(origin, report.request_body, keeper);
    }
    entry.status ??= report.status;
    entry.response_headers ??= this.headers(origin, report.response_headers, DISCARD);
    if (report.response_body !== undefined) {
      entry.response_body = this.body(origin, report.response_body, keeper);
      entry.response_body.truncated ||= report.response_truncated === true;
    }
    this.measure(kept);
  }

  query(tab?: number, after = 0, limit = 100): { records: Entry[]; next: number } {
    const records: Entry[] = [];
    let size = 0;
    for (const { entry } of this.kept) {
      if (records.length >= limit) break;
      if (entry.seq <= after || (tab !== undefined && entry.tab !== tab)) continue;
      size += JSON.stringify(entry).length;
      if (size > MAX_ANSWER_CHARACTERS && records.length) break;
      records.push(entry);
    }
    return { records, next: records.at(-1)?.seq ?? after };
  }

  clear(): void {
    this.kept = [];
    this.total = 0;
    this.typedSecrets = [];
  }

  /** Counts a request that changed, then drops the oldest ones over a limit. */
  private measure(kept: Kept): void {
    const size = JSON.stringify(kept.entry).length;
    this.total += size - kept.size;
    kept.size = size;
    while (this.kept.length > MAX_RECORDS || (this.total > MAX_TOTAL_CHARACTERS && this.kept.length > 1)) {
      this.total -= this.kept.shift()!.size;
    }
  }

  private find(requestId: string): Kept | undefined {
    // A redirect keeps its request id: the newest entry is the current hop.
    return this.kept.findLast((kept) => kept.requestId === requestId);
  }

  private redactTyped(value: string): string {
    if (!this.typedSecrets.length || !value) return value;
    let out = value;
    for (const secret of [...this.typedSecrets].sort((a, b) => b.length - a.length)) {
      out = out.replaceAll(secret, "{{fronde:secret}}");
    }
    return out;
  }

  private text(origin: string, value: string, keeper: Keeper): string {
    return redactText(origin, this.redactTyped(value), keeper);
  }

  private headers(origin: string, headers: HeaderList, keeper: Keeper): HeaderList {
    if (!this.typedSecrets.length) return redactHeaders(origin, headers, keeper);
    const cleaned: HeaderList = headers.map(([name, value]) => [name, this.redactTyped(value)]);
    return redactHeaders(origin, cleaned, keeper);
  }

  private body(origin: string, text: string, keeper: Keeper): Body {
    // Redact first: a cut could split a secret in a way that no rule matches.
    const redacted = this.text(origin, text, keeper);
    return {
      text: redacted.slice(0, MAX_RECORDED_CHARACTERS),
      truncated: redacted.length > MAX_RECORDED_CHARACTERS,
    };
  }
}
