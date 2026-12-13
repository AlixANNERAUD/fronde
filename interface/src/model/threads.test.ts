import { afterEach, describe, expect, it, vi } from "vitest";
import { FirstMessage } from "./turns";
import type { ThreadSummary } from "../protocol/generated";
import { hello as helloMessage, summary, user } from "../test-messages";
import { activity, archive, findThreads, indicator, rename, Threads, wakeTime } from "./threads";

const ids = (rows: ReturnType<Threads["rows"]>) => rows.map((row) => [row.summary.id, row.depth]);

describe("threads", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it("lists the most recent first, each sub-agent under its parent", () => {
    const threads = new Threads();
    threads.apply({
      type: "threads",
      threads: [
        summary(1, "Fronde", "09:00"),
        summary(2, "Garage", "11:00", { open_requests: 2 }),
        summary(3, "c", "08:00", { parent: 2 }),
        summary(4, "d", "10:00"),
        summary(5, "e", "10:30", { parent: 2 }),
        summary(6, "f", "12:00", { archived: true }),
        // Its parent is archived: it shows at the top level.
        summary(7, "g", "07:00", { parent: 6 }),
        summary(8, "h", "07:30", { parent: 5 }),
      ],
    });
    threads.setFolded(2, false);
    threads.setFolded(5, false);
    expect(ids(threads.rows())).toEqual([[2, 0], [5, 1], [8, 2], [3, 1], [4, 0], [1, 0], [7, 0]]);
    expect(ids(threads.rows("archived"))).toEqual([[6, 0]]);
    expect(threads.rows().filter((row) => row.waiting).map((row) => row.summary.id)).toEqual([2]);
  });

  const listed = (...threads: ThreadSummary[]) => {
    const model = new Threads();
    model.apply({ type: "threads", threads });
    return model;
  };

  it("only offers an overview for this hello, its list and the completed replay", () => {
    const threads = new Threads(2);
    const list = [summary(2, "Projet"), summary(3, "Tests", "09:00", { parent: 2 })];
    threads.nextHello();
    threads.apply({ type: "threads", threads: list });
    threads.apply(helloMessage(2, "log", 1));
    expect(threads.overview(2)).toBeUndefined();
    threads.apply({ type: "threads", threads: list });
    expect(threads.overview(2)).toBeUndefined();
    threads.apply(user(1, "Bonjour"));
    const first = threads.overview(2);
    expect(first?.children).toEqual([list[1]]);
    expect(first?.more).toBe(false);
    expect(threads.overview(3)).toBeUndefined();
    threads.resetStream();
    expect(threads.overview(2)).toBeUndefined();
    threads.nextHello();
    threads.apply(helloMessage(2, "log", 1));
    expect(threads.overview(2)).toBeUndefined();
    threads.apply({ type: "threads", threads: list });
    const next = threads.overview(2);
    expect(next?.children).toEqual([list[1]]);
    expect(next?.stream).not.toBe(first?.stream);
    threads.apply({ type: "threads", threads: [list[1]!] });
    expect(threads.overview(2)).toBeUndefined();
    threads.open(3);
    threads.apply({ type: "threads", threads: list });
    expect(threads.overview(2)).toBeUndefined();
    expect(threads.overview(3)).toBeUndefined();
  });

  it("bounds direct children, waiting then working then recent, without changing the list", () => {
    const threads = new Threads(2);
    const list = [
      summary(2, "Projet", "12:00", { parent: 2 }),
      summary(3, "Ancienne", "07:00", { parent: 2, pinned: true }),
      summary(4, "Réponse", "08:00", { parent: 2, open_requests: 1 }),
      summary(5, "Exécution", "09:00", { parent: 2, status: "running" }),
      summary(6, "Récente", "11:00", { parent: 2, status: "done" }),
      summary(7, "Autre", "12:00", { parent: 3, open_requests: 1 }),
      summary(8, "Archivée", "12:00", { parent: 2, archived: true }),
      summary(9, "En file", "09:00", { parent: 2, status: "queued" }),
    ];
    threads.nextHello();
    threads.apply(helloMessage(2, "log", 0));
    threads.apply({ type: "threads", threads: list });
    const first = threads.overview(2);
    expect(first?.children.map(({ id }) => id)).toEqual([4, 9, 5]);
    expect(first?.more).toBe(true);
    expect(threads.list.map(({ id }) => id)).toEqual([2, 3, 4, 5, 6, 7, 8, 9]);
    threads.apply({ type: "threads", threads: list.filter(({ id }) => id !== 5 && id !== 9) });
    expect(threads.overview(2)?.children.map(({ id }) => id)).toEqual([4, 6, 3]);
    expect(threads.overview(2)?.stream).toBe(first?.stream);
    expect(threads.overview(2)?.more).toBe(false);
  });

  it("finds titles across folds and inherited sections without changing the order or the folds", () => {
    const threads = listed(
      summary(1, "Fronde", "09:00"),
      summary(2, "Réglée", "08:00", { settled: true }),
      summary(3, "Préparer le café", "10:00", { parent: 2 }),
      summary(4, "Café à préparer", "07:00", { pinned: true }),
      summary(5, "PREPARER LE CAFE", "12:00", { archived: true }),
      summary(6, "Café", "11:00", { model: "preparer" }),
    );
    expect(findThreads(threads.list, "  caFé   prepar ")?.map(({ summary, section }) => [summary.id, section]))
      .toEqual([[4, "active"], [5, "archived"], [3, "settled"]]);
    expect(threads.list.map((thread) => thread.id)).toEqual([1, 2, 3, 4, 5, 6]);
    expect(ids(threads.rows("settled"))).toEqual([[2, 0]]);
  });

  it("distinguishes no query from no match and treats punctuation literally", () => {
    const list = [summary(1, "Version 1.0"), summary(2, "Version 110")];
    expect(findThreads(list, "  ")).toBeUndefined();
    expect(findThreads(list, "[.*")).toEqual([]);
    expect(findThreads(list, "1.0")?.map(({ summary }) => summary.id)).toEqual([1]);
  });

  it("shows the threads put aside in their own sections, the pinned ones first", () => {
    const threads = listed(
      summary(1, "Fronde", "09:00"),
      summary(2, "Pinned", "08:00", { pinned: true }),
      summary(3, "Newest", "12:00"),
      summary(4, "Snoozed", "11:00", { snoozed_until: "2026-11-18T09:00:00Z" }),
      summary(5, "Settled", "10:00", { settled: true }),
      summary(6, "Quiet sub-agent", "07:00", { parent: 5 }),
      summary(7, "Working sub-agent", "06:00", { parent: 5, status: "running" }),
      summary(8, "Archived", "05:00", { archived: true, settled: true }),
      summary(9, "Of the archived", "04:00", { parent: 8 }),
    );
    threads.setFolded(5, false);
    expect(ids(threads.rows())).toEqual([[2, 0], [3, 0], [1, 0], [7, 0], [9, 0]]);
    expect(ids(threads.rows("snoozed"))).toEqual([[4, 0]]);
    expect(ids(threads.rows("settled"))).toEqual([[5, 0], [6, 1]]);
    expect(ids(threads.rows("archived"))).toEqual([[8, 0]]);
  });

  it("shows a marked thread as new until the mark is gone, even while it is open", () => {
    const threads = listed(summary(1, "Fronde", "09:00", { unread: true }), summary(2, "b", "08:00"));
    expect(states(threads, 1)).toEqual([[1, "new"], [2, undefined]]);
    list(threads, summary(1, "Fronde", "09:00"), summary(2, "b", "08:00"));
    expect(states(threads, 1)).toEqual([[1, undefined], [2, undefined]]);
  });

  it("says when a snoozed thread is back", () => {
    const now = new Date(2026, 11, 11, 10);
    expect(wakeTime(new Date(2026, 11, 11, 18), now)).toBe("jusqu’à 18:00");
    expect(wakeTime(new Date(2026, 11, 14, 9), now)).toBe("jusqu’au 14/12 à 09:00");
  });

  it("folds the sub-agents unless one at any depth runs, is queued or waits", () => {
    const tree = (more: Partial<ThreadSummary>) =>
      listed(
        summary(1, "Parent", "12:00"),
        summary(2, "Child", "11:00", { parent: 1 }),
        summary(3, "Grandchild", "10:00", { parent: 2, ...more }),
      );
    const quiet = tree({ status: "done" }).rows();
    expect(ids(quiet)).toEqual([[1, 0]]);
    expect(quiet[0]).toMatchObject({ descendants: 2, folded: true, waiting: false });
    expect(ids(tree({ status: "running" }).rows())).toEqual([[1, 0], [2, 1], [3, 2]]);
    expect(ids(tree({ status: "queued" }).rows())).toEqual([[1, 0], [2, 1], [3, 2]]);
    expect(ids(tree({ open_requests: 1 }).rows())).toEqual([[1, 0], [2, 1], [3, 2]]);
  });

  const states = (threads: Threads, open?: number) =>
    threads.rows().map((row) => [row.summary.id, indicator(row, row.summary.id === open)]);

  it("shows one state per thread, a card first, and nothing for a quiet one", () => {
    const threads = listed(
      summary(1, "idle", "12:00"),
      summary(2, "cancelled", "11:00", { status: "cancelled" }),
      summary(3, "done", "10:00", { status: "done" }),
      summary(4, "queued", "09:00", { status: "queued" }),
      summary(5, "failed", "08:00", { status: "failed" }),
      summary(6, "running", "07:00", { status: "running" }),
      summary(7, "waits", "06:00", { status: "running", open_requests: 1 }),
      summary(8, "failed and waits", "05:00", { status: "failed", open_requests: 1 }),
    );
    expect(states(threads)).toEqual([
      [1, undefined],
      [2, undefined],
      [3, undefined],
      [4, "queued"],
      [5, "failed"],
      [6, "running"],
      [7, "waiting"],
      [8, "waiting"],
    ]);
  });

  it("makes a folded parent speak for the sub-agents it hides", () => {
    const threads = listed(
      summary(1, "Parent", "12:00", { status: "failed" }),
      summary(2, "Child", "11:00", { parent: 1, status: "running" }),
    );
    expect(states(threads)).toEqual([[1, "failed"], [2, "running"]]);
    threads.setFolded(1, true);
    expect(states(threads)).toEqual([[1, "running"]]);
  });

  const list = (threads: Threads, ...summaries: ThreadSummary[]) =>
    threads.apply({ type: "threads", threads: summaries });
  const done = (id: number, updated: string, more: Partial<ThreadSummary> = {}) =>
    summary(id, `t${id}`, updated, { status: "done", ...more });

  it("marks what finished since the person last saw the thread, across page loads", () => {
    // The first list a browser gets holds nothing new.
    const threads = listed(done(1, "09:00"), done(2, "08:00"));
    expect(states(threads)).toEqual([[1, undefined], [2, undefined]]);

    list(threads, done(1, "09:00"), done(2, "10:00"), done(3, "11:00"));
    expect(states(threads)).toEqual([[3, "new"], [2, "new"], [1, undefined]]);
    // The open thread is never new.
    expect(states(threads, 2)).toEqual([[3, "new"], [2, undefined], [1, undefined]]);

    threads.rows().find((row) => row.summary.id === 2)!.see();
    expect(states(threads)).toEqual([[3, "new"], [2, undefined], [1, undefined]]);
    const reloaded = listed(done(1, "09:00"), done(2, "10:00"), done(3, "11:00"));
    expect(states(reloaded)).toEqual([[3, "new"], [2, undefined], [1, undefined]]);
    list(reloaded, done(1, "09:00"), done(2, "12:00"), done(3, "11:00"));
    expect(states(reloaded)).toEqual([[2, "new"], [3, "new"], [1, undefined]]);
  });

  it("does not mark a thread as new because it was renamed or archived", () => {
    const threads = listed(done(1, "09:00"), done(2, "08:00"));
    list(threads, done(1, "09:00"), done(2, "10:00", { title: "Garage" }));
    expect(states(threads)).toEqual([[2, undefined], [1, undefined]]);
    list(threads, done(1, "09:00"), done(2, "11:00", { title: "Garage", archived: true }));
    expect(threads.rows("archived")[0]!.unseen).toBe(false);
    // One that was new stays new.
    list(threads, done(1, "12:00"), done(2, "11:00"));
    list(threads, done(1, "13:00", { title: "Devis" }), done(2, "11:00"));
    expect(threads.rows()[0]).toMatchObject({ unseen: true });
  });

  it("keeps what each tab of the browser saw", () => {
    const first = listed(done(1, "09:00"), done(2, "08:00"), done(3, "08:00"));
    const second = listed(done(1, "09:00"), done(2, "08:00"), done(3, "08:00"));
    list(first, done(1, "09:00"), done(2, "10:00"), done(3, "10:00"));
    list(second, done(1, "09:00"), done(2, "10:00"), done(3, "10:00"));
    first.rows().find((row) => row.summary.id === 2)!.see();
    second.rows().find((row) => row.summary.id === 3)!.see();
    const reloaded = listed(done(1, "09:00"), done(2, "10:00"), done(3, "10:00"));
    expect(states(reloaded)).toEqual([[3, undefined], [2, undefined], [1, undefined]]);
  });

  it("holds a lone thread as seen", () => {
    const threads = listed(done(1, "09:00"));
    list(threads, done(1, "10:00"));
    list(threads, done(1, "10:00"), done(2, "11:00"));
    expect(states(threads)).toEqual([[2, "new"], [1, undefined]]);
  });

  it("keeps what was seen for the page when the storage is unavailable", () => {
    const refuse = () => {
      throw new Error("storage refused");
    };
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(refuse);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(refuse);
    const threads = listed(done(1, "09:00"), done(2, "08:00"));
    list(threads, done(1, "09:00"), done(2, "10:00"));
    expect(states(threads)).toEqual([[2, "new"], [1, undefined]]);
    threads.rows()[0]!.see();
    expect(states(threads)).toEqual([[2, undefined], [1, undefined]]);
  });

  it("survives a cycle in the parents", () => {
    // The same id twice, once as its own parent, and two threads that are each other's parent.
    const rows = listed(
      summary(1, "Top", "12:00"),
      summary(1, "Self", "12:00", { parent: 1 }),
      summary(2, "A", "11:00", { parent: 3 }),
      summary(3, "B", "10:00", { parent: 2 }),
    ).rows();
    expect(ids(rows)).toEqual([[1, 0]]);
  });

  it("keeps the waiting signal of a sub-agent through a fold", () => {
    const threads = listed(
      summary(1, "Parent", "12:00"),
      summary(2, "Child", "11:00", { parent: 1, open_requests: 1 }),
    );
    expect(threads.rows().map((row) => row.waiting)).toEqual([false, true]);
    threads.setFolded(1, true);
    expect(ids(threads.rows())).toEqual([[1, 0]]);
    expect(threads.rows()[0]).toMatchObject({ folded: true, waiting: true });
  });

  it("unfolds the ancestors of the shown thread while it is shown", () => {
    const threads = listed(
      summary(1, "Parent", "12:00"),
      summary(2, "Child", "11:00", { parent: 1 }),
      summary(3, "Grandchild", "10:00", { parent: 2 }),
    );
    threads.setFolded(1, true);
    threads.open(3);
    expect(ids(threads.rows())).toEqual([[1, 0], [2, 1], [3, 2]]);
    expect(threads.rows().map((row) => row.holdsCurrent)).toEqual([true, true, false]);
    threads.open(1);
    expect(ids(threads.rows())).toEqual([[1, 0]]);
  });

  it("keeps the choice of a fold across page loads, and does without storage", () => {
    const parent = [summary(1, "Parent"), summary(2, "Child", "09:00", { parent: 1 })];
    listed(...parent).setFolded(1, false);
    expect(listed(...parent).rows()).toHaveLength(2);

    const refuse = () => {
      throw new Error("storage refused");
    };
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(refuse);
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(refuse);
    const threads = listed(...parent);
    expect(threads.rows()).toHaveLength(1);
    threads.setFolded(1, false);
    expect(threads.rows()).toHaveLength(2);
  });

  it("names the provider and model of each row", () => {
    const threads = new Threads();
    threads.apply({
      type: "threads",
      threads: [summary(1, "a", "10:00", { model: "opus" }), summary(2, "b", "09:00")],
      providers: [{ id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] }],
    });
    expect(threads.rows().map((row) => row.agent)).toEqual([
      { provider: "Claude", model: "Opus" },
      { provider: "Claude" },
    ]);
  });

  it("keeps each thread's chat, and names the thread in its hello", () => {
    const threads = new Threads();
    expect(threads.nextHello()).toEqual({ type: "hello", last_seq: 0, thread: 1 });
    threads.apply(helloMessage(1, "main", 1));
    threads.apply(user(1, "Salut"));
    threads.open(2);
    expect(threads.nextHello()).toEqual({ type: "hello", last_seq: 0, thread: 2 });
    // An entry of the main thread still on its way goes to the main thread's chat.
    threads.apply(user(2, "Encore"));
    expect(threads.chatOf(1)?.lastSeq).toBe(2);
    expect(threads.chat().lastSeq).toBe(0);
    threads.apply(helloMessage(2, "deux", 1));
    threads.apply(user(1, "Range le garage"));
    expect(threads.chat().rows).toHaveLength(1);
    threads.open(1);
    expect(threads.nextHello()).toEqual({ type: "hello", last_seq: 2, log_id: "main", thread: 1 });
  });

  it("keeps what the node offers, and sends a create again with the same choice", () => {
    const threads = new Threads();
    const providers = [{ id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] }];
    threads.apply({ type: "threads", threads: [summary(1, "Fronde")], providers });
    expect(threads.providers).toEqual(providers);
    const create = {
      type: "create",
      client_id: "c1",
      text: "Range",
      provider: "claude",
      model: "opus",
    } as const;
    threads.sent(new FirstMessage("c1", "Range", { provider: "claude", model: "opus" }));
    expect(threads.pendingCreate()).toEqual(create);
  });

  it("shows a created thread once the server names it", () => {
    const threads = new Threads();
    threads.sent(new FirstMessage("c1", "Range"));
    expect(threads.creatingText()).toBe("Range");
    expect(threads.pendingCreate()).toEqual({ type: "create", client_id: "c1", text: "Range" });
    expect(threads.apply({ type: "created", client_id: "other", thread: 3 })).toBeUndefined();
    expect(threads.apply({ type: "created", client_id: "c1", thread: 4 })).toEqual({
      type: "created",
      thread: 4,
    });
    expect(threads.nextHello()).toEqual({ type: "hello", last_seq: 0, thread: 4 });
    expect(threads.current).toBe(4);
    expect(threads.pendingCreate()).toBeUndefined();
  });

  it("keeps quota readings when the usage message omits account activity", () => {
    const threads = new Threads();
    const readings = [{ account: "claude", known_since: "2026-12-08T09:00:00Z", windows: [] }];
    threads.apply({ type: "usage", reserve: 30, usage: readings });
    expect(threads.usage).toEqual({ reserve: 30, readings, accounts: [] });
  });

  it("keeps a refusal until dismissed", () => {
    const threads = new Threads();
    threads.sent(new FirstMessage("c1", "x"));
    threads.apply({ type: "thread_refused", client_id: "c1", reason: "Non." });
    expect(threads.creatingText()).toBeUndefined();
    expect(threads.pendingCreate()).toBeUndefined();
    expect(threads.refusal?.reason).toBe("Non.");
    threads.dismissRefusal();
    expect(threads.refusal).toBeUndefined();
  });

  it("checks a new title and never archives the main thread", () => {
    expect(rename(2, "  Garage ")).toEqual({
      message: { type: "rename", thread: 2, title: "Garage" },
    });
    expect(rename(2, "a\u202eb")).toHaveProperty("error");
    expect(rename(2, "x".repeat(81))).toHaveProperty("error");
    expect(archive(1, true)).toBeUndefined();
    expect(archive(2, true)).toEqual({ type: "archive", thread: 2, archived: true });
  });

  it("shows the time of today's activity, else the day", () => {
    const now = new Date(2026, 10, 17, 22, 30);
    expect(activity(new Date(2026, 10, 17, 9, 5), now)).toBe("09:05");
    expect(activity(new Date(2026, 10, 16, 23, 59), now)).toBe("16/11");
    expect(activity(new Date(2025, 11, 31, 10, 0), now)).toBe("31/12/2025");
  });
});
