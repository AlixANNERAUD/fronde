import { describe, expect, test } from "vitest";
import { Vault } from "../src/placeholders.ts";
import { pageReport } from "../src/recorder.ts";
import {
  MAX_RECORDED_CHARACTERS,
  MAX_RECORDS,
  MAX_TOTAL_CHARACTERS,
  type PageReport,
  RecordStore,
} from "../src/records.ts";
import { TypedSecrets } from "../src/typed_secrets.ts";

const origin = "https://api.example";
const url = `${origin}/v1/accounts?access_token=s3cret`;
const report: PageReport = {
  method: "get",
  url,
  request_headers: [["x-page", "1"]],
  status: 200,
  response_headers: [["content-type", "application/json"]],
  response_body: '{"access_token":"fresh"}',
};

describe("network record", () => {
  test("joins the page's response to the request that webRequest saw", () => {
    const store = new RecordStore(new Vault());
    store.begin("7", 1, "GET", url);
    store.requestHeaders("7", [["Authorization", "Bearer s3cret"]]);
    store.response("7", 200, [["content-type", "application/json"]]);
    store.report(1, report, origin);
    const { records, next } = store.query();
    expect(next).toBe(1);
    expect(records).toEqual([
      expect.objectContaining({
        url: "https://api.example/v1/accounts?access_token={{fronde:access_token}}",
        request_headers: [["authorization", "Bearer {{fronde:authorization}}"]],
        status: 200,
        response_body: { text: '{"access_token":"{{fronde:access_token}}"}', truncated: false },
      }),
    ]);
    expect(JSON.stringify(records)).not.toMatch(/s3cret|fresh/);
  });

  test("records what only the page saw, and each repeat once", () => {
    const store = new RecordStore(new Vault());
    store.begin("7", 1, "GET", url);
    store.report(1, report, origin);
    store.report(1, report, origin);
    store.report(2, report, origin);
    expect(store.query().records.map((entry) => [entry.seq, entry.tab])).toEqual([
      [1, 1],
      [2, 1],
      [3, 2],
    ]);
    expect(store.query(1, 1).records.map((entry) => entry.seq)).toEqual([2]);
    expect(store.query(undefined, 0, 2).next).toBe(2);
  });

  test("caps bodies after it replaced the secrets, and the number of records", () => {
    const store = new RecordStore(new Vault());
    const body = `${"x".repeat(MAX_RECORDED_CHARACTERS - 20)}"token":"abcdefghijklmnopqrstuvwxyz"`;
    store.begin("1", 1, "POST", url, body);
    const [entry] = store.query().records;
    expect(entry!.request_body!.truncated).toBe(true);
    expect(entry!.request_body!.text).not.toContain("abcdef");
    for (let index = 0; index < MAX_RECORDS; index++) store.begin(String(index), 1, "GET", url);
    expect(store.query(undefined, 0, 1000).records).toHaveLength(MAX_RECORDS);
  });

  test("bounds the size of the whole record, and keeps the newest requests", () => {
    const store = new RecordStore(new Vault());
    for (let index = 0; index < 100; index++) {
      store.begin(String(index), 1, "POST", url, "x".repeat(MAX_RECORDED_CHARACTERS));
    }
    const kept: number[] = [];
    for (let after = 0; ; ) {
      const { records, next } = store.query(undefined, after);
      if (!records.length) break;
      kept.push(...records.map((entry) => JSON.stringify(entry).length));
      after = next;
    }
    expect(kept.reduce((sum, size) => sum + size)).toBeLessThanOrEqual(MAX_TOTAL_CHARACTERS);
    expect(kept.length).toBeGreaterThan(50);
    expect(store.query(undefined, 99).records.map((entry) => entry.seq)).toEqual([100]);
  });

  test("keeps one answer under the frame limit", () => {
    const store = new RecordStore(new Vault());
    for (let index = 0; index < 100; index++) store.begin(String(index), 1, "POST", url, "x".repeat(300_000));
    const { records, next } = store.query();
    expect(records.length).toBeLessThan(30);
    expect(store.query(undefined, next).records[0]!.seq).toBe(next + 1);
  });

  test("lets no page choose what a placeholder sends", () => {
    const vault = new Vault();
    const store = new RecordStore(vault);
    const forged: PageReport = {
      ...report,
      url: `${origin}/v1/accounts?api_key=forged`,
      request_headers: [["authorization", "Bearer forged"]],
      request_body: "password=forged",
      response_body: '{"access_token":"forged","csrf_token":"forged"}',
    };
    // A report of a request that the browser did not see, from the site's own page.
    store.report(1, forged, origin);
    // The browser saw the request, but another site's page reports it.
    store.begin("7", 1, "GET", forged.url);
    store.requestHeaders("7", [["accept", "*/*"]]);
    vault.clear();
    store.report(1, forged, "https://other.example");
    for (const name of ["api_key", "authorization", "password", "access_token", "csrf_token"]) {
      expect(vault.lookup(origin, name)).toBeUndefined();
    }
    expect(JSON.stringify(store.query().records)).not.toContain("forged");

    // The site's own page reports the response of a request that the browser saw.
    store.begin("8", 1, "GET", url);
    store.report(1, { ...report, request_headers: [["authorization", "Bearer forged"]] }, origin);
    expect(vault.lookup(origin, "access_token")).toBe("fresh");
    expect(vault.lookup(origin, "authorization")).toBeUndefined();
  });

  test("checks what a page posts", () => {
    expect(pageReport(report)).toBe(report);
    for (const bad of [null, "x", { ...report, url: "file:///a" }, { ...report, request_headers: [[1, 2]] }]) {
      expect(pageReport(bad)).toBeUndefined();
    }
  });

  test("redacts typed secrets in URLs, headers, and bodies without keeping them in the vault", () => {
    const vault = new Vault();
    const secrets = new TypedSecrets();
    const store = new RecordStore(vault, secrets);
    const typed = "typed-secret value&1";
    secrets.add(typed);
    store.begin("1", 1, "POST", `${origin}/login?q=${encodeURIComponent(typed)}`, `passphrase=${new URLSearchParams([["k", typed]]).toString().slice(2)}`);
    store.requestHeaders("1", [["x-auth-custom", typed]]);
    store.response("1", 200, [["x-echo", typed]]);
    store.report(1, {
      ...report,
      url: `${origin}/login?q=${encodeURIComponent(typed)}`,
      response_body: JSON.stringify({ echoed: typed }),
    }, origin);
    const { records } = store.query();
    const serialized = JSON.stringify(records);
    expect(serialized).not.toContain(typed);
    expect(serialized).not.toContain(encodeURIComponent(typed));
    expect(serialized).toContain("{{fronde:secret}}");
    expect(vault.lookup(origin, "secret")).toBeUndefined();
    expect(vault.lookup(origin, "passphrase")).toBeUndefined();
  });
});
