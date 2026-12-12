import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ClientMsg, ServerMsg } from "./protocol/generated";
import { Session } from "./session";
import { FakeSocket } from "./test-socket";
import { ended, entry, hello, summary, user } from "./test-messages";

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

  it.each(["send", "cancel"] as const)("blocks %s when switching A → B → A until the final replay", (type) => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 2));
    receive(user(1, "A: premier message"));
    receive(type === "send" ? ended(2) : entry(2, { type: "assistant", text: "A: réponse en cours" }));
    const action = type === "send" ? { type, thread: 1, text: "Brouillon" } as const : { type, thread: 1 } as const;
    expect(session.threads.live(1)).toBe(true);

    session.show(2);
    session.show(1);
    expect(session.send(action)).toBe(false);
    expect(socket.sent).toEqual([
      { type: "hello", thread: 1, last_seq: 0 },
      { type: "hello", thread: 2, last_seq: 0 },
    ]);
    receive(entry(3, { type: "notice", text: "A: dernière entrée sur l’ancien flux" }));
    receive(hello(2, "two", 2));
    expect(socket.sent.at(-1)).toEqual({ type: "hello", thread: 1, log_id: "main", last_seq: 3 });
    expect(session.send(action)).toBe(false);
    receive(user(1, "B: message"));
    receive(ended(2));
    receive(hello(1, "main", 4));
    expect(session.send(action)).toBe(false);
    receive(entry(4, { type: "notice", text: "A: après le retour" }));
    expect(session.threads.chatOf(2)?.rows.map(({ item }) => item)).toMatchObject([{ kind: "user", text: "B: message" }]);
    expect(session.threads.chat().rows.slice(-2).map(({ item }) => item)).toMatchObject([
      { kind: "notice", text: "A: dernière entrée sur l’ancien flux" },
      { kind: "notice", text: "A: après le retour" },
    ]);
    expect(session.send(action)).toBe(true);
    expect(socket.sent.at(-1)).toEqual(action);
  });

  it("uses a fresh stream when a refused switch could leave an old hello in flight", () => {
    const first = FakeSocket.last();
    first.open();
    receive(hello(1, "main", 1));
    receive(user(1, "A"));
    session.show(2);
    session.show(1);
    first.receive({ type: "thread_refused", thread: 2, reason: "Conversation introuvable." });
    const second = FakeSocket.last();
    expect(second).not.toBe(first);
    first.receive(hello(2, "obsolete", 0));
    second.open();
    expect(second.sent).toEqual([{ type: "hello", thread: 1, log_id: "main", last_seq: 1 }]);
    const action = { type: "cancel", thread: 1 } as const;
    expect(session.send(action)).toBe(false);
    second.receive(hello(1, "main", 1));
    expect(session.send(action)).toBe(true);
  });

  it("keeps a saved first message across restart without stopping or resending a past turn", () => {
    const first = FakeSocket.last();
    first.open();
    receive(hello(1, "main", 0));
    const files = [{ id: "original", name: "note.txt", size: 2, media_type: "text/plain" }];
    session.create("Salut", {}, files);
    const request = first.sent.at(-1);
    if (request?.type !== "create") throw new Error("no create");
    const cancel = { type: "cancel", thread: 4 } as const;
    receive({ type: "created", client_id: request.client_id, thread: 4 });
    expect(session.send(cancel)).toBe(false);
    receive(hello(4, "four", 1));
    const saved = entry(1, { type: "user", text: "Salut", attachments: files });
    receive(saved);
    first.drop(1006);
    vi.advanceTimersByTime(1000);
    const second = FakeSocket.last();
    second.open();
    expect(session.send(cancel)).toBe(false);
    receive(hello(4, "four", 3));
    receive(saved);
    receive(entry(2, { type: "notice", text: "La réponse précédente a été interrompue." }));
    expect(session.send(cancel)).toBe(false);
    receive(ended(3, "error"));
    expect(session.send(cancel)).toBe(false);
    expect(second.sent).toEqual([{ type: "hello", thread: 4, log_id: "four", last_seq: 1 }]);
    expect(session.threads.chat().rows.map(({ item }) => item)).toMatchObject([
      { kind: "user", text: "Salut", attachments: files },
      { kind: "notice" },
    ]);
    expect(session.threads.chat().turns.at(-1)).toMatchObject({ phase: "ended", outcome: "error" });
    receive(user(4, "Encore"));
    expect(session.send(cancel)).toBe(true);
    expect(second.sent.at(-1)).toEqual(cancel);
  });

  it("does not queue a create that could not be sent", () => {
    expect(session.create("À corriger")).toBe(false);
    FakeSocket.last().open();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", last_seq: 0, thread: 1 }]);
  });

  it("replays the exact first message, not the current contents of the draft", () => {
    const first = FakeSocket.last();
    first.open();
    receive(hello(1, "main", 0));
    const files = [{ id: "original", name: "note.txt", size: 2, media_type: "text/plain" }];
    const choice = { provider: "codex", model: "sol" };
    const acknowledged = vi.fn();
    expect(session.create("", choice, files, acknowledged)).toBe(true);
    const request = first.sent.at(-1);
    if (request?.type !== "create") throw new Error("no create");
    choice.model = "other";
    files[0]!.id = "replacement";
    files.length = 0;
    receive({ type: "threads", threads: [summary(4, "note.txt", "10:00", { status: "done" })] });
    receive(user(1, ""));
    receive(ended(2));
    expect(acknowledged).not.toHaveBeenCalled();
    first.drop(1006);
    vi.advanceTimersByTime(1000);
    const second = FakeSocket.last();
    second.open();
    expect(second.sent.filter(({ type }) => type === "create")).toEqual([request]);
    expect(session.threads.creatingFiles()).toMatchObject([{ id: "original" }]);
    first.receive({ type: "created", client_id: request.client_id, thread: 7 });
    expect(acknowledged).not.toHaveBeenCalled();
    receive({ type: "created", client_id: request.client_id, thread: 4 });
    expect(acknowledged).toHaveBeenCalledOnce();
    expect(onCreated).toHaveBeenCalledExactlyOnceWith(4);
    receive(hello(4, "new", 1));
    second.drop(1006);
    vi.advanceTimersByTime(1000);
    FakeSocket.last().open();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 4, log_id: "new", last_seq: 0 }]);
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
    receive(hello(1, "main", 0));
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
