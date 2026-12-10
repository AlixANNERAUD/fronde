import { describe, expect, test } from "vitest";
import { decodeBase64, encodeBase64, parseMessage, parseRequest, socketUrl } from "../src/protocol.ts";

describe("frames", () => {
  test("reads a JSON object with a type", () => {
    expect(parseMessage('{"type":"welcome","later":1}')).toEqual({ type: "welcome", later: 1 });
  });

  test("ignores what is not a message", () => {
    for (const frame of ["x", "[]", "null", '{"id":"1"}', new Uint8Array()]) {
      expect(parseMessage(frame)).toBeUndefined();
    }
  });

  test("checks the fields of a request", () => {
    const request = { type: "fetch", id: "1", service: "bank", method: "GET", url: "https://a.example/" };
    expect(parseRequest(request)).toBe(request);
    expect(() => parseRequest({ ...request, url: 3 })).toThrow('Send "url" as string.');
    expect(() => parseRequest({ ...request, headers: [["a"]] })).toThrow('Send "headers"');
    expect(() => parseRequest({ type: "sign_in", id: "1", service: "a", url: "u", origins: [1] })).toThrow("origins");
  });

  test("reads null as an absent field", () => {
    expect(parseRequest({ type: "requests", id: "1", tab: null, after: null })).toEqual({ type: "requests", id: "1" });
  });

  test("accepts secret on page type and checks its type", () => {
    const request = { type: "page", id: "1", action: "type", tab: 1, ref: "e1", text: "pw", secret: true };
    expect(parseRequest(request)).toBe(request);
    expect(() => parseRequest({ ...request, secret: "yes" })).toThrow('Send "secret" as boolean');
  });

  test("refuses an unknown request type", () => {
    for (const type of ["reboot", "toString", "__proto__"]) {
      expect(() => parseRequest({ type, id: "1" })).toThrow(expect.objectContaining({ code: "unsupported" }));
    }
  });
});

test("base64 keeps every byte", () => {
  const bytes = new Uint8Array(100_000).map((_, index) => index % 256);
  expect(decodeBase64(encodeBase64(bytes))).toEqual(bytes);
  expect(() => decodeBase64("***")).toThrow("base64");
});

describe("node address", () => {
  test("gives the WebSocket address", () => {
    expect(socketUrl(" http://127.0.0.1:8484 ")).toBe("ws://127.0.0.1:8484/ws/browser");
    expect(socketUrl("https://home.example/fronde/?a#b")).toBe("wss://home.example/fronde/ws/browser");
    expect(socketUrl("http://localhost:8484/")).toBe("ws://localhost:8484/ws/browser");
    expect(socketUrl("http://[::1]:8484")).toBe("ws://[::1]:8484/ws/browser");
  });

  test("refuses plain http away from this computer", () => {
    for (const url of ["http://192.168.1.2:8484", "http://127.example", "ftp://127.0.0.1", "node"]) {
      expect(() => socketUrl(url)).toThrow();
    }
  });
});
