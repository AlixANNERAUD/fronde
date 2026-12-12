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

/** `connecting`: waiting for the socket to open or the shown chat to catch up. */
export type Status = "connecting" | "open" | "reconnecting";

/** How long changes wait to be drawn together: a replay brings many entries at once. */
const DRAW_DELAY = 16;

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
  private connection = new Connection();
  private retry: ReturnType<typeof setTimeout> | undefined;
  private drawing: ReturnType<typeof setTimeout> | undefined;
  private readonly modelSends = new Map<ThreadId, {
    id: string; logId: string; generation: number; after: number; recorded: () => void;
  }>();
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
      this.threads.resetStream();
      socket?.close();
    };
  }

  /** Recheck a turn action at send time: its button can predate the latest log entries. */
  readonly send = (message: ClientMsg): boolean => {
    // Browsers drop, without an error, what is sent to a closing socket.
    if (this.socket?.readyState !== WebSocket.OPEN) return false;
    if (message.type === "send" || message.type === "send_on_model" || message.type === "cancel") {
      const thread = message.thread ?? MAIN_THREAD;
      if (!this.threads.canSend(message) || (message.type !== "cancel" && this.sendingModel(thread))) return false;
    }
    this.socket.send(JSON.stringify(message));
    return true;
  };

  /** A socket can already be closing while its last list is still on screen. */
  overview(thread: ThreadId): Overview | undefined {
    return this.socket?.readyState === WebSocket.OPEN ? this.threads.overview(thread) : undefined;
  }

  tray(shown: ThreadId | undefined) {
    return trayOf(this.threads, shown, () => this.socket?.readyState === WebSocket.OPEN);
  }

  /** Do not append a quote to a draft that a pending receipt would clear. */
  readonly acceptsReview = (thread: ThreadId, logId: string): boolean =>
    this.socket?.readyState === WebSocket.OPEN && this.threads.live(thread, logId) && !this.sendingModel(thread);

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

  sendingModel(thread: ThreadId): boolean {
    return this.modelSends.has(thread);
  }

  /** One receipt per thread. Unlike create, this is not an idempotent command. */
  readonly sendOnModel = (
    thread: ThreadId,
    choice: Required<Choice>,
    text: string,
    files: Attachment[],
    recorded: () => void,
  ): boolean => {
    const chat = this.threads.chatOf(thread);
    if (!chat || chat.logId === undefined) return false;
    const { logId, generation, lastSeq: after } = chat;
    const id = clientId();
    const message: ClientMsg = {
      type: "send_on_model",
      client_id: id,
      thread,
      provider: choice.provider,
      model: choice.model,
      text,
      ...(files.length > 0 && { attachments: files.map((file) => file.id) }),
    };
    if (!this.send(message)) return false;
    this.modelSends.set(thread, { id, logId, generation, after, recorded });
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

  /** A model attempt is not a first-message create or an uncorrelated hello refusal. */
  private finishModelSend(message: ServerMsg): boolean {
    if ((message.type !== "sent_on_model" && message.type !== "thread_refused") || message.thread === undefined) {
      return false;
    }
    const pending = this.modelSends.get(message.thread);
    if (!pending || pending.id !== message.client_id) return false;
    if (message.type === "sent_on_model") {
      // Compare with the log at send time. An entry live-streamed after sending may
      // already be visible by the time the receipt arrives.
      if (message.log_id !== pending.logId || !Number.isSafeInteger(message.seq) || message.seq <= pending.after) {
        this.replaceSocket();
        return true;
      }
      this.threads.expectEntry(message.thread, message.log_id, message.seq);
    }
    this.modelSends.delete(message.thread);
    if (message.type === "sent_on_model") {
      pending.recorded();
    } else {
      this.threads.refusal = { thread: message.thread, clientId: message.client_id, reason: message.reason };
    }
    return true;
  }

  private loseModelSends(thread?: ThreadId): void {
    if (!this.modelSends.size) return;
    if (thread === undefined) this.modelSends.clear();
    else if (!this.modelSends.delete(thread)) return;
    this.threads.refusal = { thread, local: "sendUnconfirmed" };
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
    this.loseModelSends();
    this.threads.resetStream();
    this.lifetime?.abort();
    this.lifetime = new AbortController();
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
      if (this.finishModelSend(message)) {
        this.drawSoon();
        return;
      }
      const result = this.threads.apply(message);
      if (message.type === "hello") {
        this.connection.onHello();
        const thread = message.thread ?? MAIN_THREAD;
        const pending = this.modelSends.get(thread);
        if (pending && pending.generation !== this.threads.chatOf(thread)?.generation) this.loseModelSends(thread);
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
      this.loseModelSends();
      const action = this.connection.onClose(event.code);
      if (action.type === "sign_in") {
        // The session expired, or the server restarted and forgot it.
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
 * A new thread or model send's `client_id`: random, so that no two pages share one. `getRandomValues` also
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
