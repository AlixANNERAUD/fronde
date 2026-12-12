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
  const withReceipts = { type: "hello", thread: 1, log_id: "main", last_seq: 0, send_receipts: true } as const;

  it("only a matching plain receipt releases this draft, then the stream must catch up", () => {
    const socket = FakeSocket.last();
    socket.open();
    const recorded = vi.fn();
    const submit = () => session.sendMessage(1, undefined, "Merci", [], recorded);
    expect(submit()).toBe(false);
    receive({ ...withReceipts, last_seq: 2 });
    receive(user(1, "Un"));
    expect(submit()).toBe(false);
    receive(ended(2));
    expect(submit()).toBe(true);
    const first = socket.sent.at(-1);
    if (first?.type !== "send_with_receipt") throw new Error("no receipt requested");
    const receipt = { type: "sent", thread: 1, client_id: first.client_id, log_id: "main", seq: 3 } as const;
    receive({ ...receipt, thread: 2 });
    receive({ ...receipt, client_id: "other" });
    receive({ ...receipt, type: "sent_on_model" });
    receive({ type: "thread_refused", thread: 1, client_id: "other", reason: "Occupé." });
    expect(recorded).not.toHaveBeenCalled();
    expect(session.delivery(1)).toBe("pending");
    expect(session.acceptsReview(1, "main")).toBe(false);
    expect(submit()).toBe(false);
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Merci", [], recorded)).toBe(false);
    receive(receipt);
    receive(receipt);
    expect(recorded).toHaveBeenCalledOnce();
    expect(session.delivery(1)).toBe("recorded");
    expect(submit()).toBe(false);
    expect(session.send({ type: "cancel", thread: 1 })).toBe(false);
    receive(user(3, "Merci"));
    expect(session.delivery(1)).toBeUndefined();
    expect(submit()).toBe(false);
    receive(ended(4, "refused"));
    expect(submit()).toBe(true);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello", "send_with_receipt", "send_with_receipt"]);
  });

  it.each(["disconnect", "timeout", "wrong log", "stale seq", "unsafe seq"])(
    "keeps a plain send indeterminate through %s and a matching replay, without resending", (reason) => {
      const old = FakeSocket.last();
      old.open();
      receive(withReceipts);
      const recorded = vi.fn();
      const submit = () => session.sendMessage(1, undefined, "Même texte", [], recorded);
      expect(submit()).toBe(true);
      const first = old.sent.at(-1);
      if (first?.type !== "send_with_receipt") throw new Error("no receipt requested");
      const receipt = { type: "sent", thread: 1, client_id: first.client_id, log_id: "main", seq: 1 } as const;
      if (reason === "disconnect") {
        old.drop(1006);
        vi.advanceTimersByTime(1000);
      } else if (reason === "timeout") {
        vi.advanceTimersByTime(30_000);
      } else if (reason === "wrong log") {
        receive({ ...receipt, log_id: "other" });
      } else {
        receive({ ...receipt, seq: reason === "unsafe seq" ? Number.MAX_SAFE_INTEGER + 1 : 0 });
      }
      const next = FakeSocket.last();
      expect(next).not.toBe(old);
      next.open();
      old.receive(receipt);
      receive({ ...withReceipts, last_seq: 2 });
      session.reviewed(1); // The replay is still incomplete.
      receive(user(1, first.text));
      receive(ended(2));
      receive(receipt);
      expect(session.delivery(1)).toBe("unconfirmed");
      expect(recorded).not.toHaveBeenCalled();
      expect(submit()).toBe(false);
      expect(next.sent).toEqual([{ type: "hello", thread: 1, log_id: "main", last_seq: 0 }]);
      session.reviewed(1);
      expect(next.sent).toHaveLength(1);
      expect(submit()).toBe(true);
      expect(next.sent.at(-1)).toMatchObject({ type: "send_with_receipt", last_seq: 2 });
    },
  );

  it("scopes lost receipts to their drafts and negotiates again on a legacy socket", () => {
    const old = FakeSocket.last();
    old.open();
    receive(withReceipts);
    const recorded = vi.fn();
    expect(session.sendMessage(1, undefined, "Un", [], recorded)).toBe(true);
    session.show(2);
    receive({ ...withReceipts, thread: 2, log_id: "second" });
    expect(session.sendMessage(2, undefined, "Deux", [], recorded)).toBe(true);
    old.drop(1006);
    vi.advanceTimersByTime(1000);
    const next = FakeSocket.last();
    next.open();
    receive(hello(2, "second", 0));
    session.reviewed(1); // A stale button cannot acknowledge a hidden conversation.
    session.reviewed(2);
    expect(session.delivery(1)).toBe("unconfirmed");
    expect(session.delivery(2)).toBeUndefined();
    expect(session.sendMessage(2, undefined, "Deux", [], recorded)).toBe(true);
    expect(next.sent).toEqual([
      { type: "hello", thread: 2, log_id: "second", last_seq: 0 },
      { type: "send", text: "Deux", thread: 2 },
    ]);
    expect(session.delivery(2)).toBe("unconfirmed");
    expect(recorded).not.toHaveBeenCalled();
    vi.advanceTimersByTime(60_000);
    expect(FakeSocket.last()).toBe(next);
  });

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

  it.each(["drop", "replacement"])("keeps usage on a thread switch, not a socket %s", (reason) => {
    const first = FakeSocket.last();
    first.open();
    receive(hello(1, "main", 0));
    const usage = (account: string): ServerMsg => ({
      type: "usage", reserve: 30,
      accounts: [{ account, provider: "codex", running: 0, idle: 0, queued: 0 }],
      usage: [{ account, known_since: "2026-11-17T10:00:00Z", windows: [] }],
    });
    receive(usage("first"));
    session.show(2);
    expect(session.threads.usage?.accounts[0]?.account).toBe("first");
    if (reason === "drop") {
      first.drop(1006);
      expect(session.threads.usage).toBeUndefined();
      vi.advanceTimersByTime(1000);
    } else {
      session.show(1);
      first.receive({ type: "thread_refused", thread: 2, reason: "Conversation introuvable." });
    }
    const second = FakeSocket.last();
    expect(second).not.toBe(first);
    expect(session.threads.usage).toBeUndefined();
    second.open();
    first.receive(usage("late"));
    expect(session.threads.usage).toBeUndefined();
    second.receive(usage("second"));
    first.receive(usage("late"));
    expect(session.threads.usage?.readings.map((row) => row.account)).toEqual(["second"]);
    second.receive({ type: "usage", reserve: 30, usage: [] });
    expect(session.threads.usage).toEqual({ reserve: 30, accounts: [], readings: [] });
  });

  it.each(["send", "cancel", "send_on_model"] as const)("blocks %s when switching A → B → A until the final replay", (type) => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 2));
    receive(user(1, "A: premier message"));
    receive(type === "cancel" ? entry(2, { type: "assistant", text: "A: réponse en cours" }) : ended(2));
    const action: ClientMsg = type === "cancel"
      ? { type, thread: 1 }
      : type === "send_on_model"
        ? { type, thread: 1, provider: "claude", model: "large", client_id: "one", text: "Brouillon" }
        : { type, thread: 1, text: "Brouillon" };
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

  it("uses the same live stream guard for plain and chosen-model messages", () => {
    const socket = FakeSocket.last();
    socket.open();
    const recorded = vi.fn();
    const send = () => session.send({ type: "send", text: "Encore", thread: 1 });
    const onModel = () => session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded);
    expect(send()).toBe(false);
    expect(onModel()).toBe(false);
    receive(hello(1, "main", 2));
    receive(user(1, "Premier"));
    expect(send()).toBe(false);
    expect(onModel()).toBe(false);
    receive(ended(2));
    expect(onModel()).toBe(true);
    // The entry for that message may not have reached either a button or the local chat yet.
    expect(send()).toBe(false);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello", "send_on_model"]);
  });

  it("keeps the existing replay gate closed between the receipt and its committed entry", () => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 0));
    const recorded = vi.fn();
    const send = () => session.send({ type: "send", text: "Ancien", thread: 1 });
    const onModel = () => session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded);
    expect(onModel()).toBe(true);
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    const ack = { type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "main", seq: 1 } as const;
    receive(ack);
    expect(recorded).toHaveBeenCalledOnce();
    expect(session.threads.live(1)).toBe(false);
    expect(send()).toBe(false);
    expect(onModel()).toBe(false);
    receive(user(1, sent.text));
    expect(session.threads.live(1)).toBe(true);
    expect(send()).toBe(false); // The turn is now visibly running.
    receive(ended(2));
    expect(send()).toBe(true);
  });

  it.each([1, 2])("rejects a receipt for sequence %i already present before sending", (seq) => {
    const old = FakeSocket.last();
    old.open();
    receive(hello(1, "main", 2));
    receive(user(1, "Premier"));
    receive(ended(2));
    const recorded = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded)).toBe(true);
    const sent = old.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    receive({ type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "main", seq });
    expect(recorded).not.toHaveBeenCalled();
    expect(session.delivery(1)).toBe("unconfirmed");
    expect(session.threads.live(1)).toBe(false);
    const next = FakeSocket.last();
    expect(next).not.toBe(old);
    next.open();
    expect(next.sent).toEqual([{ type: "hello", thread: 1, log_id: "main", last_seq: 2 }]);
  });

  it.each([
    { kind: "replaced", logId: "after", last: 2 },
    { kind: "shortened", logId: "before", last: 0 },
  ])("keeps the pending draft on a $kind log", ({ logId, last }) => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "before", 2));
    receive(user(1, "Premier"));
    receive(ended(2));
    const recorded = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded)).toBe(true);
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    receive(hello(1, logId, last));
    expect(session.delivery(1)).toBe("unconfirmed");
    receive({ type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "before", seq: 3 });
    expect(recorded).not.toHaveBeenCalled();
  });

  it("accepts a receipt after the send's entry has already been streamed", () => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 2));
    receive(user(1, "Premier"));
    receive(ended(2));
    const recorded = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded)).toBe(true);
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    receive(user(3, sent.text));
    receive(ended(4));
    receive({ type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "main", seq: 3 });
    expect(recorded).toHaveBeenCalledOnce();
    expect(FakeSocket.last()).toBe(socket);
    expect(session.threads.live(1)).toBe(true);
  });

  it("allows an intervening notice on a model send that did not bind a cursor", () => {
    const socket = FakeSocket.last();
    socket.open();
    receive(withReceipts);
    const recorded = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded)).toBe(true);
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    receive({ type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "main", seq: 2 });
    expect(recorded).toHaveBeenCalledOnce();
    receive(entry(1, { type: "notice", text: "Info" }));
    expect(session.delivery(1)).toBe("recorded");
    receive(user(2, sent.text));
    expect(session.delivery(1)).toBeUndefined();
    expect(FakeSocket.last()).toBe(socket);
  });

  it.each([
    { mismatch: "an unsafe sequence", seq: Number.MAX_SAFE_INTEGER + 1 },
    { mismatch: "a missing sequence from an older node", seq: undefined },
    { mismatch: "the wrong log", seq: 1, log_id: "other" },
  ])("rejects $mismatch and never gates a new socket on the old receipt", ({ mismatch: _, ...invalid }) => {
    const old = FakeSocket.last();
    old.open();
    receive(hello(1, "main", 0));
    const recorded = vi.fn();
    const onModel = () => session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded);
    expect(onModel()).toBe(true);
    const sent = old.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    const ack = { type: "sent_on_model", thread: 1, client_id: sent.client_id, log_id: "main", seq: 1 } as const;
    receive({ ...ack, ...invalid } as ServerMsg);
    expect(recorded).not.toHaveBeenCalled();
    const next = FakeSocket.last();
    expect(next).not.toBe(old);
    expect(session.delivery(1)).toBe("unconfirmed");
    expect(session.threads.live(1, "main")).toBe(false);
    next.open();
    receive(hello(1, "new", 0));
    old.receive({ ...ack, seq: Number.MAX_SAFE_INTEGER });
    receive({ ...ack, seq: Number.MAX_SAFE_INTEGER });
    expect(recorded).not.toHaveBeenCalled();
    expect(session.threads.live(1, "new")).toBe(true);
    expect(onModel()).toBe(false);
    session.reviewed(1);
    expect(onModel()).toBe(true);
  });

  it("does not pass a model refusal through the unrelated create receipt", () => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 0));
    const modelRecorded = vi.fn();
    const created = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], modelRecorded)).toBe(true);
    const model = socket.sent.at(-1);
    if (model?.type !== "send_on_model") throw new Error("no model send");
    expect(session.create("Une autre", {}, [], created)).toBe(true);
    const first = session.threads.pendingCreate();
    const refusal = { type: "thread_refused", client_id: model.client_id, thread: 1, reason: "Modèle indisponible." } as const;
    receive({ ...refusal, thread: 2 });
    expect(session.delivery(1)).toBe("pending");
    expect(session.threads.refusal).toBeUndefined();
    receive(refusal);
    expect(session.delivery(1)).toBeUndefined();
    expect(modelRecorded).not.toHaveBeenCalled();
    expect(session.threads.refusal).toEqual({ clientId: model.client_id, thread: 1, reason: refusal.reason });
    expect(session.threads.pendingCreate()).toBe(first);
    expect(created).not.toHaveBeenCalled();
    receive({ ...refusal, reason: "Retardé" });
    expect(session.threads.refusal?.reason).toBe(refusal.reason);
  });

  it("keeps the draft and restarts the stream if the socket is replaced with a model send pending", () => {
    const socket = FakeSocket.last();
    socket.open();
    receive(hello(1, "main", 0));
    const recorded = vi.fn();
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], recorded)).toBe(true);
    session.show(2);
    session.show(1);
    receive({ type: "thread_refused", thread: 2, reason: "Conversation introuvable." });
    const next = FakeSocket.last();
    expect(next).not.toBe(socket);
    expect(session.delivery(1)).toBe("unconfirmed");
    next.open();
    receive(hello(1, "main", 0));
    expect(next.sent).toEqual([{ type: "hello", thread: 1, log_id: "main", last_seq: 0 }]);
    expect(recorded).not.toHaveBeenCalled();
  });

  it("validates diff provenance using the active stream, including its log identity", () => {
    const socket = FakeSocket.last();
    socket.open();
    expect(session.threads.live(1, "before")).toBe(false);
    receive(hello(1, "before", 2));
    receive(user(1, "Premier"));
    expect(session.threads.live(1, "before")).toBe(false);
    receive(ended(2));
    expect(session.threads.live(1, "before")).toBe(true);
    socket.drop(1006);
    expect(session.threads.live(1, "before")).toBe(false);
    vi.advanceTimersByTime(1000);
    FakeSocket.last().open();
    receive(hello(1, "after", 0));
    expect(session.threads.live(1, "after")).toBe(true);
    expect(session.threads.live(1, "before")).toBe(false);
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

  it("correlates a model send to one draft and never replays it on reconnect", () => {
    const saved = vi.fn();
    const first = FakeSocket.last();
    first.open();
    receive(hello(1, "main", 0));
    expect(session.sendMessage(1, { provider: "claude", model: "large" }, "Encore", [], saved)).toBe(true);
    const message = first.sent.at(-1);
    if (message?.type !== "send_on_model") throw new Error("no model send");
    expect(session.sendMessage(1, { provider: "claude", model: "small" }, "Autre", [], saved)).toBe(false);
    receive({ type: "sent_on_model", client_id: message.client_id, thread: 2, log_id: "two", seq: 1 });
    receive({ type: "sent_on_model", client_id: "stale", thread: 1, log_id: "main", seq: 1 });
    expect(session.delivery(1)).toBe("pending");
    first.drop(1006);
    expect(session.delivery(1)).toBe("unconfirmed");
    vi.advanceTimersByTime(1000);
    FakeSocket.last().open();
    expect(FakeSocket.last().sent).toEqual([{ type: "hello", thread: 1, last_seq: 0, log_id: "main" }]);
    receive({ type: "sent_on_model", client_id: message.client_id, thread: 1, log_id: "main", seq: 1 });
    expect(saved).not.toHaveBeenCalled();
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
