// The thread list and each thread's chat: which thread the page shows, which one the server
// streams, and what to send to switch, start, rename or archive one. `organize.ts` has what pins,
// snoozes and settles them.

import { checkTitle } from "../protocol/check";
import {
  type Attachment,
  MAIN_THREAD,
  type ClientMsg,
  type ProviderChoice,
  type ServerMsg,
  type ThreadId,
  type ThreadSummary,
} from "../protocol/generated";
import { Chat } from "./chat";
import { agentLabel, type Choice } from "./choice";
import type { Usage } from "./usage";

/** The part of the list a thread shows in. */
export type Section = "active" | "snoozed" | "settled" | "archived";

function pinnedThenRecent(a: ThreadSummary, b: ThreadSummary): number {
  return (
    Number(b.pinned ?? false) - Number(a.pinned ?? false) ||
    Date.parse(b.updated_at) - Date.parse(a.updated_at) ||
    b.id - a.id
  );
}

const plain = (text: string) => text.normalize("NFD").replace(/[\u0300-\u036f]/gu, "").toLowerCase();

/** Match only titles the node already listed, even under a fold. A blank query keeps the usual tree. */
export function findThreads(list: ThreadSummary[], query: string) {
  const text = plain(query).trim();
  if (!text) return undefined;
  const words = text.split(/\s+/);
  const sections = sectionsOf(list);
  return list
    .filter(({ title }) => {
      const name = plain(title);
      return words.every((word) => name.includes(word));
    })
    .sort(pinnedThenRecent)
    .map((summary) => ({ summary, section: sections.get(summary.id)! }));
}

/** A thread as the list shows it: under its parent, one level further in per ancestor. */
export type ListRow = {
  summary: ThreadSummary;
  /** 0 for a thread the user started, 1 for its sub-agent's thread, and so on. */
  depth: number;
  /** It has cards waiting for an answer, or a sub-agent it hides has: « Attend ta réponse ». */
  waiting: boolean;
  /** It runs, or a sub-agent it hides does: « En cours ». */
  running: boolean;
  /** It was marked unread, or a sub-agent it hides was. */
  marked: boolean;
  /** Its last activity is newer than the last one the person saw. */
  unseen: boolean;
  /** Records that the person has seen its last activity. */
  see: () => void;
  /** The number of sub-agents below this thread, at every depth. */
  descendants: number;
  /** The list hides these sub-agents. */
  folded: boolean;
  /** The shown thread is one of these sub-agents, so they cannot be folded. */
  holdsCurrent: boolean;
  /** The provider and model, as the conversation's header names them. */
  agent: string;
};

/** What a row says of its thread's state; a quiet thread says nothing. */
export type Indicator = "waiting" | "running" | "queued" | "failed" | "new";

/** The one state to show for `row`; `open` says that the page shows this thread. */
export function indicator(row: ListRow, open: boolean): Indicator | undefined {
  if (row.waiting) return "waiting";
  if (row.running) return "running";
  // A mark shows even on the open thread, until it is opened again.
  if (row.marked) return "new";
  switch (row.summary.status) {
    case "queued":
    case "failed":
      return row.summary.status;
    case "done":
      return row.unseen && !open ? "new" : undefined;
    default:
      return undefined;
  }
}

/** A thread message the server refused, for the page to say why. */
export type ThreadRefusal = { thread?: ThreadId; clientId?: string; reason: string };

/** The threads the page knows, and the chat of each thread it showed. */
export class Threads {
  /** The threads as the server last listed them, oldest first. */
  list: ThreadSummary[] = [];
  /** What a new thread may run on, as the server last said: the default provider first. */
  providers: ProviderChoice[] = [];
  /** The thread the page shows. */
  current: ThreadId;
  /** The last thread message the server refused, until dismissed. */
  refusal: ThreadRefusal | undefined;
  /** The latest quota readings and live counts for the configured accounts. */
  usage: Usage | undefined;
  /** The server asks for no password, as its last hello said. */
  noSignIn = false;
  /** `[web] mode = "simple"`, as the last hello said; `undefined` before the first one. */
  simple: boolean | undefined;
  /**
   * The thread the server streams, as its last hello said: its entries go to its chat. It
   * differs from `current` between a switch and the server's answer.
   */
  private streamed: ThreadId | undefined;
  private readonly chats = new Map<ThreadId, Chat>();
  /** The user's choices: `true` folds that thread's sub-agents. */
  private readonly folds = loadFolds();
  private readonly seen = new Seen();
  /** The thread being made, until the server says which it is. */
  private creating: ({ clientId: string; text: string; files: Attachment[] } & Choice) | undefined;
  /** The most bytes one attached file may have, once the server said it. */
  fileLimit: number | undefined;

  constructor(current: ThreadId = MAIN_THREAD) {
    this.current = current;
    this.chatFor(current);
  }

  /** The chat of the thread the page shows: the hello of a new socket names it. */
  chat(): Chat {
    return this.chatFor(this.current);
  }

  /** Thread `id`'s chat, if the page showed it. */
  chatOf(id: ThreadId): Chat | undefined {
    return this.chats.get(id);
  }

  summary(id: ThreadId): ThreadSummary | undefined {
    return this.list.find((thread) => thread.id === id);
  }

  /** The first message of the thread being made, to show while the server makes it. */
  creatingText(): string | undefined {
    return this.creating?.text;
  }

  /** The files of the first message of the thread being made. */
  creatingFiles(): Attachment[] {
    return this.creating?.files ?? [];
  }

  /**
   * The `create` to send again on a new socket while the server has not said which thread it
   * made: the same `client_id`, so that it is not made twice.
   */
  pendingCreate(): ClientMsg | undefined {
    if (!this.creating) return undefined;
    const { clientId, text, files, ...choice } = this.creating;
    return createMessage(clientId, text, choice, files);
  }

  dismissRefusal(): void {
    this.refusal = undefined;
  }

  /**
   * The threads of `section`, the pinned then the most recently active first, each followed by
   * its children.
   */
  rows(section: Section = "active"): ListRow[] {
    return this.ordered(section);
  }

  /** Hides or shows the sub-agents of thread `id`, as the user chose. */
  setFolded(id: ThreadId, folded: boolean): void {
    this.folds.set(id, folded);
    saveFolds(this.folds);
  }

  private ordered(section: Section): ListRow[] {
    const sections = sectionsOf(this.list);
    const threads = this.list.filter((thread) => sections.get(thread.id) === section);
    const ids = new Set(threads.map((thread) => thread.id));
    // A thread whose parent is in another section shows at the top level.
    const children = (parent: ThreadId | undefined) =>
      threads
        .filter((thread) =>
          parent === undefined
            ? thread.parent === undefined || !ids.has(thread.parent)
            : thread.parent === parent,
        )
        .sort(pinnedThenRecent);
    // The guard stops a cycle in the parents, which only malformed data can make.
    const below = (parent: ThreadId, met = new Set<ThreadId>([parent])): ThreadSummary[] =>
      children(parent)
        .filter((child) => !met.has(child.id) && met.add(child.id))
        .flatMap((child) => [child, ...below(child.id, met)]);
    const rows: ListRow[] = [];
    const seen = new Set<ThreadId>();
    const visit = (summary: ThreadSummary, depth: number) => {
      if (seen.has(summary.id)) return;
      seen.add(summary.id);
      const descendants = below(summary.id);
      const holdsCurrent = descendants.some((thread) => thread.id === this.current);
      // Without a choice of the user, only sub-agents that work, wait for a turn or wait for an answer show.
      const quiet = !descendants.some(
        (thread) => thread.status === "running" || thread.status === "queued" || thread.open_requests > 0,
      );
      const folded = descendants.length > 0 && !holdsCurrent && (this.folds.get(summary.id) ?? quiet);
      // A folded row also speaks for the sub-agents it hides.
      const shown = folded ? [summary, ...descendants] : [summary];
      rows.push({
        summary,
        depth,
        waiting: shown.some((thread) => thread.open_requests > 0),
        running: shown.some((thread) => thread.status === "running"),
        marked: shown.some((thread) => thread.unread),
        unseen: this.seen.unseen(summary),
        see: () => this.seen.mark(summary),
        descendants: descendants.length,
        folded,
        holdsCurrent,
        agent: agentLabel(this.providers, summary),
      });
      if (!folded) {
        for (const child of children(summary.id)) visit(child, depth + 1);
      }
    };
    for (const thread of children(undefined)) visit(thread, 0);
    return rows;
  }

  /** Shows thread `id`: the hello that streams it, from what its chat already has. */
  open(id: ThreadId): ClientMsg {
    this.current = id;
    return hello(this.chatFor(id));
  }

  /**
   * Starts a thread with its first message, on `choice`; `clientId` is the page's own, random,
   * and the same if the page sends it again.
   */
  create(clientId: string, text: string, choice: Choice = {}, files: Attachment[] = []): ClientMsg {
    this.creating = { clientId, text, files, ...choice };
    return createMessage(clientId, text, choice, files);
  }

  /**
   * Takes in what the server sent; returns what the page must send next, if anything: the hello
   * of a thread just made.
   */
  apply(message: ServerMsg): ClientMsg | undefined {
    switch (message.type) {
      case "hello":
        this.noSignIn = message.no_sign_in ?? false;
        this.simple = message.simple ?? false;
        this.fileLimit = message.attachment_size;
        this.streamed = message.thread ?? MAIN_THREAD;
        this.chatFor(this.streamed).apply(message);
        break;
      case "entry":
        if (this.streamed !== undefined) this.chats.get(this.streamed)?.apply(message);
        break;
      // Request ids are global: only the chat that shows the request changes.
      case "refused":
        for (const chat of this.chats.values()) chat.apply(message);
        break;
      case "threads":
        this.seen.update(this.list, message.threads);
        this.list = message.threads;
        this.providers = message.providers ?? [];
        break;
      case "usage":
        this.usage = {
          reserve: message.reserve,
          readings: message.usage,
          accounts: message.accounts ?? [],
        };
        break;
      case "created":
        if (this.creating?.clientId === message.client_id) {
          this.creating = undefined;
          return this.open(message.thread);
        }
        break;
      case "thread_refused":
        if (message.client_id !== undefined && this.creating?.clientId === message.client_id) {
          this.creating = undefined;
        }
        this.refusal = {
          thread: message.thread,
          clientId: message.client_id,
          reason: message.reason,
        };
        break;
    }
    return undefined;
  }

  private chatFor(id: ThreadId): Chat {
    let chat = this.chats.get(id);
    if (!chat) {
      chat = new Chat(id);
      this.chats.set(id, chat);
    }
    return chat;
  }
}

/**
 * The section of each thread: archived, else settled or snoozed as it is. A sub-agent that is
 * neither, with nothing going on, goes with a parent put aside rather than stay in the active
 * threads without it.
 */
function sectionsOf(list: ThreadSummary[]): Map<ThreadId, Section> {
  const byId = new Map(list.map((thread) => [thread.id, thread]));
  const sections = new Map<ThreadId, Section>();
  const of = (thread: ThreadSummary): Section => {
    const known = sections.get(thread.id);
    if (known) return known;
    if (thread.archived) return "archived";
    if (thread.settled) return "settled";
    if (thread.snoozed_until) return "snoozed";
    const quiet =
      thread.status !== "running" && thread.status !== "queued" && thread.open_requests === 0 && !thread.unread;
    const parent = thread.parent === undefined ? undefined : byId.get(thread.parent);
    // Set first: it stops a cycle in the parents, which only malformed data can make.
    sections.set(thread.id, "active");
    const above = quiet && parent ? of(parent) : "active";
    return above === "archived" ? "active" : above;
  };
  for (const thread of list) sections.set(thread.id, of(thread));
  return sections;
}

function createMessage(clientId: string, text: string, choice: Choice, files: Attachment[]): ClientMsg {
  const attachments = files.length > 0 ? { attachments: files.map((file) => file.id) } : {};
  return { type: "create", client_id: clientId, text, ...choice, ...attachments };
}

const FOLDS_KEY = "fronde-thread-folds";

// The storage only keeps the choices across page loads: the list works without it.
function loadFolds(): Map<ThreadId, boolean> {
  const folds = new Map<ThreadId, boolean>();
  try {
    const stored = JSON.parse(localStorage.getItem(FOLDS_KEY) ?? "{}") as Record<string, unknown>;
    for (const [id, folded] of Object.entries(stored)) {
      if (typeof folded === "boolean") folds.set(Number(id), folded);
    }
  } catch {
    // Unavailable or invalid.
  }
  return folds;
}

function saveFolds(folds: Map<ThreadId, boolean>): void {
  try {
    localStorage.setItem(FOLDS_KEY, JSON.stringify(Object.fromEntries(folds)));
  } catch {
    // Unavailable or full.
  }
}

const SEEN_KEY = "fronde-thread-seen";

/**
 * The last activity the person saw in each thread, in milliseconds of the node's clock. A thread
 * never opened is compared with `since`: the newest activity of the first list this browser got,
 * so that old conversations are not all new.
 */
class Seen {
  private since: number | undefined;
  private readonly at = new Map<ThreadId, number>();

  // Without the storage, what was seen lasts as long as the page.
  constructor() {
    this.read();
  }

  /** Takes in what another tab of this browser saw: the later mark wins. */
  private read(): void {
    try {
      const stored = JSON.parse(localStorage.getItem(SEEN_KEY) ?? "{}") as {
        since?: unknown;
        at?: Record<string, unknown>;
      };
      if (typeof stored.since === "number" && this.since === undefined) this.since = stored.since;
      for (const [id, at] of Object.entries(stored.at ?? {})) {
        if (typeof at === "number" && at > (this.at.get(Number(id)) ?? -Infinity)) this.at.set(Number(id), at);
      }
    } catch {
      // Unavailable or invalid.
    }
  }

  unseen(thread: ThreadSummary): boolean {
    const seen = this.at.get(thread.id) ?? this.since;
    return seen !== undefined && Date.parse(thread.updated_at) > seen;
  }

  mark(thread: ThreadSummary): void {
    const at = Date.parse(thread.updated_at);
    if (at <= (this.at.get(thread.id) ?? -Infinity)) return;
    this.at.set(thread.id, at);
    this.save();
  }

  /** Takes in a new list of threads, `previous` being the one before. */
  update(previous: ThreadSummary[], threads: ThreadSummary[]): void {
    this.read();
    // A thread that left the list (deleted) needs no mark any more.
    const listed = new Set(threads.map((thread) => thread.id));
    for (const id of this.at.keys()) if (!listed.has(id)) this.at.delete(id);
    if (this.since === undefined && threads.length > 0) {
      this.since = Math.max(...threads.map((thread) => Date.parse(thread.updated_at)));
      this.save();
    }
    // A lone thread has no list beside it: it is the conversation the person has open.
    if (threads.length === 1) this.mark(threads[0]!);
    // A rename or an archive moves `updated_at`, but brings nothing to read.
    for (const thread of threads) {
      const before = previous.find((other) => other.id === thread.id);
      if (!before || this.unseen(before)) continue;
      if (before.title !== thread.title || before.archived !== thread.archived) this.mark(thread);
    }
  }

  private save(): void {
    // Another tab can have saved marks since this one read them.
    this.read();
    try {
      localStorage.setItem(SEEN_KEY, JSON.stringify({ since: this.since, at: Object.fromEntries(this.at) }));
    } catch {
      // Unavailable or full.
    }
  }
}

/** The hello that streams `chat`'s thread, naming what the chat already has. */
export function hello(chat: Chat): ClientMsg {
  return { type: "hello", last_seq: chat.lastSeq, log_id: chat.logId, thread: chat.thread };
}

/** The message that renames thread `id`, or why `title` is not one. */
export function rename(id: ThreadId, title: string): { message: ClientMsg } | { error: string } {
  const checked = checkTitle(title);
  return "error" in checked
    ? checked
    : { message: { type: "rename", thread: id, title: checked.title } };
}

/** Archives thread `id`, or brings it back; nothing for the main thread, which never is. */
export function archive(id: ThreadId, archived: boolean): ClientMsg | undefined {
  return id === MAIN_THREAD ? undefined : { type: "archive", thread: id, archived };
}

const two = (number: number) => String(number).padStart(2, "0");

/** When a snoozed thread is back, in the page's time: the time, and the day if it is not today. */
export function wakeTime(until: Date, now: Date): string {
  const time = `${two(until.getHours())}:${two(until.getMinutes())}`;
  if (until.toDateString() === now.toDateString()) return `jusqu’à ${time}`;
  return `jusqu’au ${activity(until, now)} à ${time}`;
}

/** The last activity as the list shows it, in the page's time: the time today, else the day. */
export function activity(at: Date, now: Date): string {
  if (at.toDateString() === now.toDateString()) return `${two(at.getHours())}:${two(at.getMinutes())}`;
  const day = `${two(at.getDate())}/${two(at.getMonth() + 1)}`;
  return at.getFullYear() === now.getFullYear() ? day : `${day}/${at.getFullYear()}`;
}
