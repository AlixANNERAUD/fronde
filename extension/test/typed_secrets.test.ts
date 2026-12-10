import { describe, expect, test, vi } from "vitest";
import { Connection, type Socket } from "../src/connection.ts";
import { decodeBase64, encodeBase64, RequestError } from "../src/protocol.ts";
import { SECRET_PLACEHOLDER, TypedSecrets } from "../src/typed_secrets.ts";

const SECRET = 'hunter2 "x"&<y>';

function typed(...secrets: string[]): TypedSecrets {
  const store = new TypedSecrets();
  for (const secret of secrets) store.add(secret);
  return store;
}

const base64 = (text: string): string => encodeBase64(new TextEncoder().encode(text));
const text = (encoded: unknown): string => new TextDecoder().decode(decodeBase64(String(encoded)));

/** What the node receives for a request whose answer is `handle`'s. */
async function sentFor(secrets: TypedSecrets, handle: () => Promise<unknown>): Promise<string> {
  const sent: string[] = [];
  const socket: Socket = {
    send: (data) => sent.push(data),
    close: () => undefined,
    onopen: null,
    onmessage: null,
    onclose: null,
    onerror: null,
  };
  const connection = new Connection({
    socket: () => socket,
    load: async () => ({ nodeUrl: "http://127.0.0.1:8484", credentials: { device_id: "d1", device_token: "t" } }),
    save: async () => undefined,
    forget: async () => undefined,
    device: async () => ({ name: "test", browser: "chrome", extension_version: "0.1.0" }),
    handle,
    redact: (value) => secrets.result(value),
    cancel: () => undefined,
    dropped: () => undefined,
    alive: () => undefined,
  });
  await connection.start();
  socket.onopen!();
  socket.onmessage!({ data: JSON.stringify({ type: "welcome" }) });
  socket.onmessage!({ data: JSON.stringify({ type: "requests", id: "r1" }) });
  await vi.waitFor(() => expect(sent).toHaveLength(2));
  await connection.unpair();
  return sent[1]!;
}

describe("typed secrets", () => {
  test("hides every echo of a result: address, text, title and body", async () => {
    const form = new URLSearchParams([["q", SECRET]]).toString();
    const echo = {
      url: `https://bank.example/search?${form}`,
      title: `Results for ${SECRET}`,
      content: `no results for ${SECRET}\ntext ${JSON.stringify(SECRET)}`,
      tabs: [{ tab: 1, url: `https://bank.example/${encodeURI(SECRET)}`, title: SECRET }],
      headers: [["x-echo", encodeURIComponent(SECRET)]],
      body: base64(`<input value="hunter2 &quot;x&quot;&amp;&lt;y&gt;"> é ${SECRET}`),
    };
    const frame = await sentFor(typed(SECRET), async () => echo);
    expect(frame).not.toContain("hunter2");
    const { value } = JSON.parse(frame) as { value: typeof echo };
    expect(value.url).toBe(`https://bank.example/search?q=${SECRET_PLACEHOLDER}`);
    expect(value.title).toBe(`Results for ${SECRET_PLACEHOLDER}`);
    expect(text(value.body)).toBe(`<input value="${SECRET_PLACEHOLDER}"> é ${SECRET_PLACEHOLDER}`);
  });

  test("hides the secret in an error, and keeps its code", async () => {
    const frame = await sentFor(typed("invalid_request"), async () => {
      throw new RequestError("invalid_request", "The page said invalid_request.");
    });
    expect(JSON.parse(frame)).toMatchObject({
      error: { code: "invalid_request", message: `The page said ${SECRET_PLACEHOLDER}.` },
    });
  });

  test("hides a secret of any length, and line breaks written either way", () => {
    expect(typed("123").text("?pin=123")).toBe(`?pin=${SECRET_PLACEHOLDER}`);
    const store = typed("first\r\nsecond");
    for (const echoed of ["first\r\nsecond", "first\nsecond", "firstsecond", "first second", "first%0D%0Asecond"]) {
      expect(store.text(`<${echoed}>`), echoed).toBe(`<${SECRET_PLACEHOLDER}>`);
    }
    // A placeholder is not searched again for a secret that it contains.
    expect(typed("secret", "fronde").text("secret")).toBe(SECRET_PLACEHOLDER);
  });

  test("hides the start of a secret where a text or a body was cut", () => {
    const store = typed("abcdefghij");
    const result = store.result({
      content: 'text "x abcdef…"\nmore abcde',
      truncated: true,
      body: base64("tail abcdefg"),
    }) as { content: string; body: string };
    expect(result.content).toBe(`text "x ${SECRET_PLACEHOLDER}…"\nmore ${SECRET_PLACEHOLDER}`);
    expect(text(result.body)).toBe(`tail ${SECRET_PLACEHOLDER}`);
    // Without a cut, a start of the secret is ordinary text.
    expect(store.text("abcdef")).toBe("abcdef");
  });

  test("leaves a binary file alone for a few bytes, not for a whole secret", () => {
    const binary = encodeBase64(Uint8Array.from([0xff, 0x61, 0x62, 0x63, 0x00]));
    expect((typed("abc").result({ body: binary }) as { body: string }).body).toBe(binary);
    const long = encodeBase64(Uint8Array.from([0xff, ...new TextEncoder().encode("abcdef")]));
    const hidden = (typed("abcdef").result({ body: long }) as { body: string }).body;
    expect(atob(hidden)).toBe(`ÿ${SECRET_PLACEHOLDER}`);
  });

  test("keeps the secrets for a restarted background page", () => {
    const saved = vi.fn();
    const store = new TypedSecrets(saved);
    store.add("kept-secret");
    store.add("kept-secret");
    expect(saved).toHaveBeenCalledOnce();
    const next = new TypedSecrets();
    next.load(saved.mock.calls[0]![0] as string[]);
    expect(next.text("a kept-secret")).toBe(`a ${SECRET_PLACEHOLDER}`);
  });
});
