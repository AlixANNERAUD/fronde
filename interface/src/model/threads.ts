// The thread list and each thread's chat: which thread the page shows, which one the server
// streams, and what to send to switch, start, rename or archive one.

import { checkTitle } from "../protocol/check";
import {
  type Attachment,
  MAIN_THREAD,
  type ClientMsg,
  type ProviderChoice,
  type ServerMsg,
  type ThreadId,
  type ThreadStatus,
  type ThreadSummary,
} from "../protocol/generated";
import { Chat } from "./chat";
import { agentLabel, type Choice } from "./choice";
import type { Usage } from "./usage";

/** A thread as the list shows it: under its parent, one level further in per ancestor. */
export type ListRow = {
  summary: ThreadSummary;
  /** 0 for a thread the user started, 1 for its sub-agent's thread, and so on. */
  depth: number;
  /** It has cards waiting for an answer, or a sub-agent it hides has: « attend ta réponse ». */
  waiting: boolean;
  /** The number of sub-agents below this thread, at every depth. */
  descendants: number;
  /** The list hides these sub-agents. */
  folded: boolean;
  /** The shown thread is one of these sub-agents, so they cannot be folded. */
  holdsCurrent: boolean;
  /** The provider and model, as the conversation's header names them. */
  agent: string;
};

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

  /** The threads not archived, the most recently active first, each followed by its children. */
  rows(): ListRow[] {
    return this.ordered(false);
  }

  /** The archived threads, ordered as `rows`. */
  archivedRows(): ListRow[] {
    return this.ordered(true);
  }

  /** Hides or shows the sub-agents of thread `id`, as the user chose. */
  setFolded(id: ThreadId, folded: boolean): void {
    this.folds.set(id, folded);
    saveFolds(this.folds);
  }

  private ordered(archived: boolean): ListRow[] {
    const threads = this.list.filter((thread) => (thread.archived ?? false) === archived);
    const ids = new Set(threads.map((thread) => thread.id));
    // A thread whose parent is not among these (archived apart) shows at the top level.
    const children = (parent: ThreadId | undefined) =>
      threads
        .filter((thread) =>
          parent === undefined
            ? thread.parent === undefined || !ids.has(thread.parent)
            : thread.parent === parent,
        )
        .sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at) || b.id - a.id);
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
      rows.push({
        summary,
        depth,
        waiting: summary.open_requests > 0 || (folded && descendants.some((thread) => thread.open_requests > 0)),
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

export const STATUS_LABELS: Record<ThreadStatus, string> = {
  idle: "Inactive",
  queued: "En file d'attente",
  running: "En cours",
  done: "Terminée",
  failed: "Échec",
  cancelled: "Interrompue",
};

const two = (number: number) => String(number).padStart(2, "0");

/** The last activity as the list shows it, in the page's time: the time today, else the day. */
export function activity(at: Date, now: Date): string {
  if (at.toDateString() === now.toDateString()) return `${two(at.getHours())}:${two(at.getMinutes())}`;
  const day = `${two(at.getDate())}/${two(at.getMonth() + 1)}`;
  return at.getFullYear() === now.getFullYear() ? day : `${day}/${at.getFullYear()}`;
}
