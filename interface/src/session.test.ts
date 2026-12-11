import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClientMsg, ServerMsg } from "./protocol/generated";
import { Session } from "./session";
import { FakeSocket } from "./test-socket";
import { hello, user } from "./test-messages";

describe("session", () => {
  let session: Session;
  let stop: () => void;
  const onCreated = vi.fn();
  const onSignedOut = vi.fn();

  beforeEach(() => {
    vi.useFakeTimers();
    FakeSocket.install();
    session = new Session({ thread: 1, url: "ws://node/ws", onCreated, onSignedOut });
    stop = session.start();
  });
  afterEach(() => {
    stop();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.resetAllMocks();
  });

  const receive = (message: ServerMsg) => FakeSocket.last().receive(message);

  it("reconnects and asks only for the entries after the last one", () => {
    const first = FakeSocket.last();
    expect(session.send({ type: "cancel" })).toBe(false);
    first.open();
    expect(first.sent).toEqual([{ type: "hello", last_seq: 0, thread: 1 }]);
    receive(hello(1, "main", 2));
    receive(user(1, "Salut"));
    receive(user(2, "Encore"));
    first.drop(1006);
    expect(session.status).toBe("reconnecting");
    expect(session.send({ type: "cancel" })).toBe(false);
    vi.advanceTimersByTime(999);
    expect(FakeSocket.all).toHaveLength(1);
    vi.advanceTimersByTime(1);
    const second = FakeSocket.last();
    expect(second).not.toBe(first);
    second.open();
    expect(second.sent).toEqual([{ type: "hello", last_seq: 2, log_id: "main", thread: 1 }]);
    receive(hello(1, "main", 2));
    receive(user(2, "Encore"));
    expect(session.threads.chat().rows).toHaveLength(2);
  });

  it("does not queue a create that could not be sent", () => {
    expect(session.create("À corriger")).toBe(false);
    FakeSocket.last().open();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", last_seq: 0, thread: 1 }]);
  });

  it("asks again, with the same id, for a thread it did not hear back about", () => {
    FakeSocket.last().open();
    const acknowledge = vi.fn();
    expect(session.create("Range le garage", undefined, undefined, acknowledge)).toBe(true);
    const asked = FakeSocket.last().sent.at(-1) as Extract<ClientMsg, { type: "create" }>;
    expect(asked.client_id.length).toBeLessThanOrEqual(64);
    expect(session.create("Ne remplace pas l’essai en cours")).toBe(false);
    receive({ type: "thread_refused", client_id: "another-try", reason: "Refusé" });
    FakeSocket.last().drop(1006);
    vi.advanceTimersByTime(1000);
    FakeSocket.last().open();
    expect(FakeSocket.last().sent.at(-1)).toEqual(asked);
    receive({ type: "created", client_id: "another-try", thread: 3 });
    expect(acknowledge).not.toHaveBeenCalled();
    receive({ type: "created", client_id: asked.client_id, thread: 4 });
    expect(onCreated).toHaveBeenCalledWith(4);
    expect(FakeSocket.last().sent.at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 4 });
    receive({ type: "created", client_id: asked.client_id, thread: 4 });
    expect(acknowledge).toHaveBeenCalledOnce();
  });

  it("draws a burst of entries once", () => {
    const drawn = vi.fn();
    session.subscribe(drawn);
    FakeSocket.last().open();
    receive(hello(1, "main", 3));
    drawn.mockClear();
    receive(user(1, "a"));
    receive(user(2, "b"));
    receive(user(3, "c"));
    expect(drawn).not.toHaveBeenCalled();
    vi.advanceTimersByTime(20);
    expect(drawn).toHaveBeenCalledTimes(1);
  });

  it("retries at once when the page comes back to the foreground", () => {
    FakeSocket.last().drop(1006);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(FakeSocket.all).toHaveLength(2);
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all).toHaveLength(2);
  });

  it("goes to sign in when the server closes with 4401", () => {
    FakeSocket.last().drop(4401);
    expect(onSignedOut).toHaveBeenCalledOnce();
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all).toHaveLength(1);
  });

  it("closes for good when stopped", () => {
    const socket = FakeSocket.last();
    socket.open();
    stop();
    expect(socket.readyState).toBe(WebSocket.CLOSED);
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.all).toHaveLength(1);
  });
});
