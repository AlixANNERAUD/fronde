import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { Connection, type ConnectionDependencies, PING_MS, type Socket } from "../src/connection.ts";
import { type Credentials, RequestError } from "../src/protocol.ts";
import { TypedSecrets } from "../src/typed_secrets.ts";

class FakeSocket implements Socket {
  sent: Record<string, unknown>[] = [];
  closed = false;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  readonly url: string;

  constructor(url: string) {
    this.url = url;
  }

  send(data: string): void {
    this.sent.push(JSON.parse(data));
  }

  close(): void {
    this.closed = true;
  }

  async receive(message: object): Promise<void> {
    this.onmessage?.({ data: JSON.stringify(message) });
    await vi.advanceTimersByTimeAsync(0);
  }
}

const device = { name: "test", browser: "chrome" as const, extension_version: "0.1.0" };

function setup(credentials?: Credentials, typed = new TypedSecrets()) {
  const sockets: FakeSocket[] = [];
  let stored = credentials;
  const dependencies: ConnectionDependencies = {
    socket: (url) => {
      sockets.push(new FakeSocket(url));
      return sockets.at(-1)!;
    },
    load: async () => ({ nodeUrl: "http://127.0.0.1:8484", ...(stored && { credentials: stored }) }),
    save: async (_url, next) => {
      stored = next;
    },
    forget: vi.fn(async () => {
      stored = undefined;
    }),
    device: async () => device,
    handle: vi.fn(async () => ({ done: true })),
    redact: (value) => typed.result(value),
    cancel: vi.fn(),
    dropped: vi.fn(),
    alive: vi.fn(),
  };
  const connection = new Connection(dependencies);
  const socket = () => sockets.at(-1)!;
  return { connection, dependencies, sockets, socket, stored: () => stored };
}

const credentials = { device_id: "d1", device_token: "secret" };

async function connected(typed?: TypedSecrets) {
  const run = setup(credentials, typed);
  await run.connection.start();
  run.socket().onopen!();
  await run.socket().receive({ type: "welcome" });
  return run;
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("pairing", () => {
  test("sends the code once and keeps the token", async () => {
    const run = setup();
    const paired = run.connection.pair("http://127.0.0.1:8484", " K7QF 2MXD ");
    await vi.advanceTimersByTimeAsync(0);
    run.socket().onopen!();
    expect(run.socket().url).toBe("ws://127.0.0.1:8484/ws/browser");
    expect(run.socket().sent).toEqual([{ type: "pair", protocol: 3, code: "K7QF2MXD", device }]);
    await run.socket().receive({ type: "paired", ...credentials });
    await paired;
    expect(run.stored()).toEqual(credentials);
    expect(run.connection.status).toBe("connected");
  });

  test("does not retry a refused code", async () => {
    const run = setup();
    const paired = run.connection.pair("http://127.0.0.1:8484", "x").catch((error: Error) => error.message);
    await vi.advanceTimersByTimeAsync(0);
    run.socket().onopen!();
    await run.socket().receive({ type: "refused", reason: "bad_code" });
    expect(await paired).toContain("Code refusé");
    await vi.advanceTimersByTimeAsync(120_000);
    expect(run.sockets).toHaveLength(1);
    expect(run.connection.status).toBe("unpaired");
  });

  test("keeps nothing when the node does not answer", async () => {
    const run = setup();
    const paired = run.connection.pair("http://127.0.0.1:8484", "x").catch(() => "failed");
    await vi.advanceTimersByTimeAsync(0);
    run.socket().onerror!();
    expect(await paired).toBe("failed");
    expect(run.connection.status).toBe("unpaired");
  });

  test("keeps the earlier pairing until the new node accepts", async () => {
    const run = await connected();
    const refused = run.connection.pair("http://127.0.0.1:9000", "wrong").catch(() => "refused");
    await vi.advanceTimersByTimeAsync(0);
    run.socket().onopen!();
    await run.socket().receive({ type: "refused", reason: "bad_code" });
    expect(await refused).toBe("refused");
    expect(run.dependencies.forget).not.toHaveBeenCalled();
    expect(run.stored()).toEqual(credentials);
    run.socket().onopen!();
    expect(run.socket().sent[0]).toMatchObject({ type: "hello", ...credentials });

    const next = { device_id: "d2", device_token: "other" };
    const paired = run.connection.pair("http://127.0.0.1:9000", "right");
    await vi.advanceTimersByTimeAsync(0);
    run.socket().onopen!();
    await run.socket().receive({ type: "paired", ...next });
    await paired;
    expect(run.dependencies.forget).toHaveBeenCalledOnce();
    expect(run.stored()).toEqual(next);
  });

  test("forgets a revoked device", async () => {
    for (const message of [{ type: "revoked" }, { type: "refused", reason: "unknown_device" }]) {
      const run = await connected();
      await run.socket().receive(message);
      expect(run.stored()).toBeUndefined();
      expect(run.connection.status).toBe("unpaired");
      await vi.advanceTimersByTimeAsync(120_000);
      expect(run.sockets).toHaveLength(1);
    }
  });

  test("tells the node when the person unpairs", async () => {
    const run = await connected();
    await run.connection.unpair();
    expect(run.socket().sent.at(-1)).toEqual({ type: "unpair" });
    expect(run.stored()).toBeUndefined();
  });
});

describe("connection", () => {
  test("says hello with the token", async () => {
    const run = await connected();
    expect(run.socket().sent[0]).toEqual({ type: "hello", protocol: 3, device, ...credentials });
  });

  test("reconnects with a growing delay, and starts over after a welcome", async () => {
    const run = setup(credentials);
    await run.connection.start();
    for (const seconds of [1, 2, 4, 8, 16, 32, 60, 60]) {
      const count = run.sockets.length;
      run.socket().onclose!();
      await vi.advanceTimersByTimeAsync(seconds * 1000 - 1);
      expect(run.sockets).toHaveLength(count);
      await vi.advanceTimersByTimeAsync(1);
      expect(run.sockets).toHaveLength(count + 1);
    }
    await run.socket().receive({ type: "welcome" });
    run.socket().onclose!();
    await vi.advanceTimersByTimeAsync(1000);
    expect(run.sockets).toHaveLength(10);
  });

  test("pings, and drops a node that stays silent", async () => {
    const run = await connected();
    const first = run.socket();
    await vi.advanceTimersByTimeAsync(PING_MS);
    expect(first.sent.at(-1)).toEqual({ type: "ping" });
    await vi.advanceTimersByTimeAsync(PING_MS * 2);
    expect(first.closed).toBe(true);
    expect(run.dependencies.dropped).toHaveBeenCalled();
  });

  test("opens no second socket", async () => {
    const run = await connected();
    await run.connection.start();
    expect(run.sockets).toHaveLength(1);
  });
});

describe("requests", () => {
  const request = { type: "requests", id: "r1" };

  test("answers each request", async () => {
    const run = await connected();
    await run.socket().receive(request);
    expect(run.socket().sent.at(-1)).toEqual({ type: "result", id: "r1", ok: true, value: { done: true } });
  });

  test("sends the error code and origin", async () => {
    const run = await connected();
    vi.mocked(run.dependencies.handle).mockRejectedValue(
      new RequestError("origin_not_permitted", "no", "https://a.example"),
    );
    await run.socket().receive(request);
    expect(run.socket().sent.at(-1)).toEqual({
      type: "result",
      id: "r1",
      ok: false,
      error: { code: "origin_not_permitted", message: "no", origin: "https://a.example" },
    });
    await run.socket().receive({ type: "reboot", id: "r2" });
    expect(run.socket().sent.at(-1)).toMatchObject({ id: "r2", ok: false, error: { code: "unsupported" } });
  });

  test("replaces a result over the frame limit", async () => {
    const run = await connected();
    vi.mocked(run.dependencies.handle).mockResolvedValue({ body: "x".repeat(17 * 1024 * 1024) });
    await run.socket().receive(request);
    expect(run.socket().sent.at(-1)).toMatchObject({ id: "r1", ok: false, error: { code: "too_large" } });
  });

  test("sends no result after cancel, nor on another connection", async () => {
    const run = await connected();
    const answers: ((value: unknown) => void)[] = [];
    vi.mocked(run.dependencies.handle).mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
    await run.socket().receive(request);
    await run.socket().receive({ type: "cancel", id: "r1" });
    expect(run.dependencies.cancel).toHaveBeenCalledWith("r1");
    answers[0]!({});
    await run.socket().receive({ ...request, id: "r2" });
    const first = run.socket();
    first.onclose!();
    await vi.advanceTimersByTimeAsync(1000);
    answers[1]!({});
    await vi.advanceTimersByTimeAsync(0);
    expect(first.sent.map((message) => message["type"])).toEqual(["hello"]);
    expect(run.socket().sent).toEqual([]);
  });
});
