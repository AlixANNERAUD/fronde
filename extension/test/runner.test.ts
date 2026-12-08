import { describe, expect, test, vi } from "vitest";
import { Vault } from "../src/placeholders.ts";
import { decodeBase64, encodeBase64, type HeaderList, MAX_BODY_BYTES } from "../src/protocol.ts";
import { runFetch, type RunnerDependencies, splitHeaders } from "../src/runner.ts";
import { memoryGate } from "./helpers.ts";

const origin = "https://bank.example";
const base64 = (text: string) => encodeBase64(new TextEncoder().encode(text));
const text = (encoded: string) => new TextDecoder().decode(decodeBase64(encoded));

function dependencies(response: () => Response = () => new Response("ok"), redirected?: string) {
  const calls: { url: string; init: RequestInit }[] = [];
  const forced: HeaderList[] = [];
  const released = vi.fn(async () => undefined);
  const vault = new Vault();
  const result: RunnerDependencies = {
    fetch: async (url, init) => {
      calls.push({ url: String(url), init: init! });
      return response();
    },
    gate: memoryGate([origin]),
    vault,
    forceHeaders: async (_url, headers) => {
      forced.push(headers);
      return released;
    },
    watchRedirects: () => ({ target: async () => redirected, stop: () => undefined }),
  };
  return { result, calls, forced, released, vault };
}

describe("request runner", () => {
  test("fetches with the browser's cookies and returns the response", async () => {
    const run = dependencies(
      () => new Response("done", { status: 201, headers: { "content-type": "text/plain", "content-length": "4" } }),
    );
    const value = await runFetch({ method: "post", url: `${origin}/a#b`, body: base64("{}") }, run.result);
    expect(run.calls[0]!.url).toBe(`${origin}/a`);
    expect(run.calls[0]!.init).toMatchObject({ method: "POST", credentials: "include", cache: "no-store" });
    expect(value).toMatchObject({ status: 201, url: `${origin}/a`, truncated: false });
    expect(value.headers).toEqual([["content-type", "text/plain"]]);
    expect(text(value.body)).toBe("done");
    expect(run.released).toHaveBeenCalledOnce();
  });

  test("drops the headers that the browser controls", () => {
    const { sent, forced } = splitHeaders([
      ["Cookie", "a=1"],
      ["Host", "evil.example"],
      ["Content-Length", "3"],
      ["User-Agent", "node"],
      ["Sec-Fetch-Site", "same-origin"],
      ["Proxy-Authorization", "x"],
      ["Origin", origin],
      ["Referer", `${origin}/home`],
      ["Content-Type", "application/json"],
      ["Authorization", "Bearer a"],
    ]);
    expect(sent.map(([name]) => name)).toEqual(["content-type", "authorization"]);
    expect(forced).toEqual([
      ["origin", origin],
      ["referer", `${origin}/home`],
    ]);
  });

  test("sends the site's own origin with a request that writes", async () => {
    const run = dependencies();
    await runFetch({ method: "POST", url: `${origin}/a` }, run.result);
    await runFetch({ method: "GET", url: `${origin}/a` }, run.result);
    await runFetch({ method: "POST", url: `${origin}/a`, headers: [["Origin", "https://www.example"]] }, run.result);
    expect(run.forced).toEqual([[["origin", origin]], [], [["origin", "https://www.example"]]]);
  });

  test("puts recorded secrets back in the address, headers and body", async () => {
    const run = dependencies();
    run.vault.remember(origin, "access_token", "s3cret");
    await runFetch(
      {
        method: "POST",
        url: `${origin}/a?t={{fronde:access_token}}`,
        headers: [["authorization", "Bearer {{fronde:access_token}}"]],
        body: base64('{"t":"{{fronde:access_token}}"}'),
      },
      run.result,
    );
    const { url, init } = run.calls[0]!;
    expect(url).toBe(`${origin}/a?t=s3cret`);
    expect(init.headers).toEqual([["authorization", "Bearer s3cret"]]);
    expect(new TextDecoder().decode(init.body as Uint8Array)).toBe('{"t":"s3cret"}');
  });

  test("keeps a binary body as it is", async () => {
    const run = dependencies();
    await runFetch({ method: "PUT", url: origin, body: encodeBase64(new Uint8Array([255, 0, 128])) }, run.result);
    expect(run.calls[0]!.init.body).toEqual(new Uint8Array([255, 0, 128]));
  });

  test("caps the response", async () => {
    const run = dependencies(() => new Response("0123456789"));
    const value = await runFetch({ method: "GET", url: origin, max_response_bytes: 4 }, run.result);
    expect([text(value.body), value.truncated]).toEqual(["0123", true]);
    const exact = await runFetch({ method: "GET", url: origin, max_response_bytes: 10 }, run.result);
    expect(exact.truncated).toBe(false);
  });

  test("refuses a request body over the limit", async () => {
    const body = encodeBase64(new Uint8Array(MAX_BODY_BYTES + 1));
    await expect(runFetch({ method: "POST", url: origin, body }, dependencies().result)).rejects.toMatchObject({
      code: "too_large",
    });
  });

  test("sends nothing to an origin that is not allowed", async () => {
    const run = dependencies();
    await expect(runFetch({ method: "GET", url: "https://other.example/" }, run.result)).rejects.toMatchObject({
      code: "origin_not_permitted",
      origin: "https://other.example",
    });
    expect(run.calls).toEqual([]);
  });

  test("returns nothing after a redirect to an origin that is not allowed", async () => {
    const run = dependencies(() =>
      Object.defineProperty(new Response("private"), "url", { value: "https://other.example/in" }),
    );
    await expect(runFetch({ method: "GET", url: origin }, run.result)).rejects.toMatchObject({
      code: "origin_not_permitted",
      origin: "https://other.example",
    });
    expect(run.released).toHaveBeenCalledOnce();
  });

  test("names the origin of a redirect that the browser blocked", async () => {
    const run = dependencies(() => {
      throw new TypeError("Failed to fetch");
    }, "https://other.example/in");
    await expect(runFetch({ method: "GET", url: origin }, run.result)).rejects.toMatchObject({
      code: "origin_not_permitted",
      origin: "https://other.example",
    });
  });

  test("refuses a time limit out of range, before it sets a header rule", async () => {
    const run = dependencies();
    for (const timeout_ms of [0, -1, 1.5, 600_001, Number.NaN]) {
      await expect(runFetch({ method: "POST", url: origin, timeout_ms }, run.result)).rejects.toMatchObject({
        code: "invalid_request",
      });
    }
    expect([run.forced, run.calls]).toEqual([[], []]);
  });

  test("keeps the pattern characters of an address literal when a rule matches it", async () => {
    const run = dependencies();
    await runFetch({ method: "POST", url: `${origin}/a?q=*|^` }, run.result);
    await runFetch({ method: "GET", url: `${origin}/a?q=*` }, run.result);
    expect(run.calls.map((call) => call.url)).toEqual([`${origin}/a?q=%2A%7C%5E`, `${origin}/a?q=*`]);
  });

  test("reports a browser failure and releases the header rule", async () => {
    const run = dependencies(() => {
      throw new TypeError("Failed to fetch");
    });
    await expect(runFetch({ method: "GET", url: origin }, run.result)).rejects.toMatchObject({ code: "failed" });
    expect(run.released).toHaveBeenCalledOnce();
  });
});
