import { describe, expect, test } from "vitest";
import { Vault } from "../src/placeholders.ts";
import { pageReport } from "../src/recorder.ts";
import { MAX_RECORDED_CHARACTERS, MAX_RECORDS, type PageReport, RecordStore } from "../src/records.ts";

const url = "https://api.example/v1/accounts?access_token=s3cret";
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
    store.report(1, report);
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
    store.report(1, report);
    store.report(1, report);
    store.report(2, report);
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

  test("keeps one answer under the frame limit", () => {
    const store = new RecordStore(new Vault());
    for (let index = 0; index < 100; index++) store.begin(String(index), 1, "POST", url, "x".repeat(300_000));
    const { records, next } = store.query();
    expect(records.length).toBeLessThan(30);
    expect(store.query(undefined, next).records[0]!.seq).toBe(next + 1);
  });

  test("checks what a page posts", () => {
    expect(pageReport(report)).toBe(report);
    for (const bad of [null, "x", { ...report, url: "file:///a" }, { ...report, request_headers: [[1, 2]] }]) {
      expect(pageReport(bad)).toBeUndefined();
    }
  });
});
