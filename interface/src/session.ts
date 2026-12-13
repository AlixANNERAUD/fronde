// What the signed-in pages share: the threads and their socket to `/ws`. It says hello with what
// the shown thread's chat has, asks again for a thread whose making it did not hear back about,
// sends while the socket is open, retries after 1 s then up to every 30 s (at once when the page
// comes back to the foreground), and goes to sign in when the server closes with 4401.

import type { Choice } from "./model/choice";
import { Connection } from "./model/connection";
import { Threads, type Overview } from "./model/threads";
import { trayOf } from "./model/tray";
import { FirstMessage } from "./model/turns";
import { MAIN_THREAD, type Attachment, type ClientMsg, type ServerMsg, type ThreadId } from "./protocol/generated";

/** The socket can be open before a thread's hello and replay are complete. */
export type Status = "connecting" | "open" | "reconnecting";
export type ChatStatus = Status | "replaying";
export type Delivery = "pending" | "recorded" | "unconfirmed";

/** How long changes wait to be drawn together: a replay brings many entries at once. */
const DRAW_DELAY = 16;
/** A stalled peer must not hide a draft indefinitely. A timeout is not a refusal. */
const RECEIPT_TIMEOUT = 30_000;

export type SessionOptions = {
  /** The thread the first hello streams. */
  thread: ThreadId;
  url: string;
  /** The server made the thread this page asked for, and the session streams it. */
  onCreated: (id: ThreadId) => void;
  onSignedOut: () => void;
};

export class Session {
  readonly threads: Threads;
  status: Status = "connecting";
  private socket: WebSocket | undefined;
  private lifetime: AbortController | undefined;
  private handover: AbortController | null | undefined;
  private connection = new Connection();
  private retry: ReturnType<typeof setTimeout> | undefined;
  private drawing: ReturnType<typeof setTimeout> | undefined;
  private readonly sends = new Map<ThreadId, {
    receipt: "sent" | "sent_on_model"; timer: ReturnType<typeof setTimeout>;
    id: string; logId: string; generation: number; after: number; recorded: () => void;
  }>();
  private readonly unconfirmed = new Set<ThreadId>();
  private version = 0;
  private readonly listeners = new Set<() => void>();

  constructor(private readonly options: SessionOptions) {
    this.threads = new Threads(options.thread);
  }

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /** Changes each time the threads or the status do. */
  readonly snapshot = () => this.version;

  /** Cancel local work as soon as its socket goes away, even before the next redraw. */
  get socketSignal(): AbortSignal | undefined {
    return this.lifetime?.signal;
  }

  /** One authenticated hello on an open socket. Null means local only, undefined means wait. */
  get machineSignal(): AbortSignal | null | undefined {
    if (this.socket?.readyState !== WebSocket.OPEN) return;
    return this.handover === null ? null : this.handover?.signal;
  }

  /** Opens the socket; the returned function closes it for good. */
  start(): () => void {
    this.connection = new Connection();
    this.connect();
    const visible = () => {
      if (document.visibilityState === "visible" && this.connection.onVisible()) {
        clearTimeout(this.retry);
        this.connect();
      }
    };
    document.addEventListener("visibilitychange", visible);
    return () => {
      document.removeEventListener("visibilitychange", visible);
      clearTimeout(this.retry);
      clearTimeout(this.drawing);
      this.drawing = undefined;
      const socket = this.socket;
      this.socket = undefined;
      this.lifetime?.abort();
      this.loseSends();
      this.threads.resetStream();
      socket?.close();
    };
  }

  /** Recheck a turn action at send time: its button can predate the latest log entries. */
  readonly send = (message: ClientMsg): boolean => {
    // Browsers drop, without an error, what is sent to a closing socket.
    if (this.socket?.readyState !== WebSocket.OPEN) return false;
    if (message.type === "send" || message.type === "send_with_receipt" || message.type === "send_on_model" || message.type === "cancel") {
      const thread = message.thread ?? MAIN_THREAD;
      if (!this.threads.canSend(message) || (message.type !== "cancel" && this.delivery(thread))) return false;
    }
    this.socket.send(JSON.stringify(message));
    return true;
  };

  /** A socket can already be closing while its last list is still on screen. */
  preview(parent: ThreadId, child: ThreadId) {
    return this.socket?.readyState === WebSocket.OPEN ? this.threads.preview(parent, child) : undefined;
  }

  previewPending(parent: ThreadId, child: ThreadId, key: symbol) {
    return this.socket?.readyState === WebSocket.OPEN && this.threads.previewPending(parent, child, key);
  }

  overview(thread: ThreadId): Overview | undefined {
    return this.socket?.readyState === WebSocket.OPEN ? this.threads.overview(thread) : undefined;
  }

  tray(shown: ThreadId | undefined) {
    return trayOf(this.threads, shown, () => this.socket?.readyState === WebSocket.OPEN);
  }

  /** Do not append a quote to a draft that a pending receipt would clear. */
  readonly acceptsReview = (thread: ThreadId, logId: string): boolean =>
    this.socket?.readyState === WebSocket.OPEN && this.threads.live(thread, logId) && !this.sends.has(thread);

  readonly fileStream = (thread: ThreadId): number | undefined =>
    this.socket?.readyState === WebSocket.OPEN ? this.threads.fileStream(thread) : undefined;

  /** Shows thread `id`, asking only for what its chat does not have yet. */
  show(id: ThreadId): void {
    if (this.threads.current === id) return;
    this.threads.open(id);
    this.syncStream();
    this.draw();
  }

  /** Starts a thread with its first message; `acknowledged` runs only once the server made it. */
  readonly create = (text: string, choice?: Choice, files?: Attachment[], acknowledged?: () => void): boolean => {
    if (this.threads.pendingCreate()) return false;
    const first = new FirstMessage(clientId(), text, choice, files, acknowledged);
    if (!this.send(first.request)) return false;
    this.threads.sent(first);
    this.draw();
    return true;
  };

  delivery(thread: ThreadId): Delivery | undefined {
    if (this.sends.has(thread)) return "pending";
    if (this.unconfirmed.has(thread)) return "unconfirmed";
    return this.threads.awaitingEntry(thread) ? "recorded" : undefined;
  }

  /** Checking the conversation unlocks Send, never sends or discards anything. */
  readonly reviewed = (thread: ThreadId): void => {
    if (this.socket?.readyState !== WebSocket.OPEN || !this.threads.live(thread)) return;
    if (this.unconfirmed.delete(thread)) this.draw();
  };

  /** One receipt per thread. Unlike create, this is not an idempotent command. */
  readonly sendMessage = (
    thread: ThreadId,
    choice: Required<Choice> | undefined,
    text: string,
    files: Attachment[],
    recorded: () => void,
  ): boolean => {
    const chat = this.threads.chatOf(thread);
    if (!chat || chat.logId === undefined) return false;
    const { logId, generation, lastSeq: after } = chat;
    const id = clientId();
    const draft = {
      thread,
      text,
      ...(files.length > 0 && { attachments: files.map((file) => file.id) }),
    };
    const message: ClientMsg = choice
      ? { type: "send_on_model", client_id: id, provider: choice.provider, model: choice.model, ...draft }
      : this.threads.sendReceipts
        ? { type: "send_with_receipt", client_id: id, log_id: logId, last_seq: after, ...draft }
        : { type: "send", ...draft };
    if (!this.send(message)) return false;
    if (message.type === "send") {
      // Older nodes have no receipt. Not even an identical log entry identifies this tab.
      this.unconfirmed.add(thread);
    } else {
      const timer = setTimeout(() => {
        if (this.sends.get(thread)?.id !== id) return;
        this.replaceSocket();
        this.draw();
      }, RECEIPT_TIMEOUT);
      const receipt = message.type === "send_with_receipt" ? "sent" : "sent_on_model";
      this.sends.set(thread, { receipt, timer, id, logId, generation, after, recorded });
    }
    if (this.threads.refusal?.thread === thread) this.threads.dismissRefusal();
    this.draw();
    return true;
  };

  readonly dismissRefusal = (): void => {
    this.threads.dismissRefusal();
    this.draw();
  };

  readonly setFolded = (id: ThreadId, folded: boolean): void => {
    this.threads.setFolded(id, folded);
    this.draw();
  };

  /** A send is not a first-message create or an uncorrelated hello refusal. */
  private finishSend(message: ServerMsg): boolean {
    if ((message.type !== "sent" && message.type !== "sent_on_model" && message.type !== "thread_refused") || message.thread === undefined) {
      return false;
    }
    const pending = this.sends.get(message.thread);
    if (!pending || pending.id !== message.client_id) return false;
    if (message.type !== "thread_refused") {
      if (message.type !== pending.receipt) return false;
      // The plain command binds the cursor under the node's log writer. Model sends
      // predate that contract and can follow intervening notices.
      const validSeq = message.type === "sent" ? message.seq === pending.after + 1 : message.seq > pending.after;
      if (message.log_id !== pending.logId || !Number.isSafeInteger(message.seq) || !validSeq) {
        this.replaceSocket();
        return true;
      }
      this.threads.expectEntry(message.thread, message.log_id, message.seq);
    }
    clearTimeout(pending.timer);
    this.sends.delete(message.thread);
    if (message.type !== "thread_refused") {
      pending.recorded();
    } else {
      this.threads.refusal = { thread: message.thread, clientId: message.client_id, reason: message.reason };
    }
    return true;
  }

  private loseSends(thread?: ThreadId): void {
    for (const [id, pending] of this.sends) {
      if (thread !== undefined && thread !== id) continue;
      clearTimeout(pending.timer);
      this.sends.delete(id);
      this.unconfirmed.add(id);
    }
  }

  private syncStream(): void {
    const socket = this.socket;
    if (socket?.readyState !== WebSocket.OPEN) return;
    if (this.threads.needsNewSocket) {
      this.replaceSocket();
      return;
    }
    const request = this.threads.nextHello();
    if (request) this.send(request);
  }

  private replaceSocket(): void {
    const old = this.socket;
    this.status = "reconnecting";
    this.connect();
    old?.close();
  }

  private connect(): void {
    // An intentional replacement installs its socket before the old close callback, which
    // must no longer affect the stream.
    this.loseSends();
    this.threads.resetStream();
    this.lifetime?.abort();
    this.lifetime = new AbortController();
    this.handover = undefined;
    this.lifetime.signal.addEventListener("abort", () => this.handover?.abort());
    const socket = new WebSocket(this.options.url);
    this.socket = socket;
    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.connection.onOpen();
      this.status = "open";
      this.syncStream();
      // A reply lost with the last socket must not make a second thread: same `client_id`.
      const create = this.threads.pendingCreate();
      if (create) this.send(create);
      this.draw();
    };
    socket.onmessage = (event: MessageEvent) => {
      if (this.socket !== socket) return;
      let message: ServerMsg;
      try {
        message = JSON.parse(String(event.data)) as ServerMsg;
      } catch {
        return;
      }
      if (this.finishSend(message)) {
        this.drawSoon();
        return;
      }
      const result = this.threads.apply(message);
      if (message.type === "hello") {
        // A pending handover must notice a change of owner or mode before the next redraw.
        this.handover?.abort();
        this.handover = !message.no_sign_in && !message.simple && typeof message.user === "string" && message.user.trim()
          ? new AbortController() : null;
        this.connection.onHello();
        const thread = message.thread ?? MAIN_THREAD;
        const pending = this.sends.get(thread);
        if (pending && pending.generation !== this.threads.chatOf(thread)?.generation) this.loseSends(thread);
      }
      if (message.type === "hello" || message.type === "thread_refused" || result) this.syncStream();
      if (result?.type === "created") {
        result.acknowledged?.();
        this.draw();
        this.options.onCreated(result.thread);
      } else {
        this.drawSoon();
      }
    };
    socket.onclose = (event: CloseEvent) => {
      if (this.socket !== socket) return;
      this.socket = undefined;
      this.lifetime?.abort();
      this.threads.resetStream();
      this.loseSends();
      const action = this.connection.onClose(event.code);
      if (action.type === "sign_in") {
        // The session expired, or the server restarted and forgot it.
        this.draw(); // Withdraw the socket’s snapshot even if navigation stalls.
        this.options.onSignedOut();
        return;
      }
      this.status = "reconnecting";
      this.retry = setTimeout(() => {
        if (this.connection.onRetry()) this.connect();
      }, action.delay);
      this.draw();
    };
  }

  private draw(): void {
    clearTimeout(this.drawing);
    this.drawing = undefined;
    this.version += 1;
    for (const listener of this.listeners) listener();
  }

  private drawSoon(): void {
    this.drawing ??= setTimeout(() => this.draw(), DRAW_DELAY);
  }
}

/**
 * A create or send's `client_id`: random, so that no two pages share one. `getRandomValues` also
 * works over plain http, where `randomUUID` does not exist.
 */
function clientId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** `ws://` or `wss://` to this site's `/ws`. */
export function socketUrl(location: Location): string {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  return `${scheme}://${location.host}/ws`;
}
