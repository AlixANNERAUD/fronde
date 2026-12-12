// What the signed-in pages share: the threads and their socket to `/ws`. It says hello with what
// the shown thread's chat has, asks again for a thread whose making it did not hear back about,
// sends while the socket is open, retries after 1 s then up to every 30 s (at once when the page
// comes back to the foreground), and goes to sign in when the server closes with 4401.

import type { Choice } from "./model/choice";
import { Connection } from "./model/connection";
import { hello, Threads } from "./model/threads";
import { MAIN_THREAD, type Attachment, type ClientMsg, type ServerMsg, type ThreadId } from "./protocol/generated";

/** `connecting`: the first connection, before it opened. */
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
  private reviewed: { thread: ThreadId; logId: string } | undefined;
  private connection = new Connection();
  private retry: ReturnType<typeof setTimeout> | undefined;
  private drawing: ReturnType<typeof setTimeout> | undefined;
  private acknowledgeCreate: (() => void) | undefined;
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
      socket?.close();
    };
  }

  /** False when the message did not go out: nothing is sent while the socket is not open. */
  readonly send = (message: ClientMsg): boolean => {
    // Browsers drop, without an error, what is sent to a closing socket.
    if (this.socket?.readyState !== WebSocket.OPEN) return false;
    if (message.type === "hello") this.reviewed = undefined;
    this.socket.send(JSON.stringify(message));
    return true;
  };

  /** The current socket, not a cached chat, must have confirmed the log of a review. */
  readonly acceptsReview = (thread: ThreadId, logId: string): boolean =>
    this.socket?.readyState === WebSocket.OPEN &&
    this.threads.current === thread &&
    this.reviewed?.thread === thread &&
    this.reviewed.logId === logId;

  /** Shows thread `id`, asking only for what its chat does not have yet. */
  show(id: ThreadId): void {
    if (this.threads.current === id) return;
    this.send(this.threads.open(id));
    this.draw();
  }

  /** Starts a thread with its first message; `acknowledged` runs only once the server made it. */
  readonly create = (text: string, choice?: Choice, files?: Attachment[], acknowledged?: () => void): boolean => {
    if (this.socket?.readyState !== WebSocket.OPEN || this.threads.pendingCreate()) return false;
    this.acknowledgeCreate = acknowledged;
    this.send(this.threads.create(clientId(), text, choice, files));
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

  private connect(): void {
    this.reviewed = undefined;
    const socket = new WebSocket(this.options.url);
    this.socket = socket;
    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.connection.onOpen();
      this.status = "open";
      this.send(hello(this.threads.chat()));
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
      if (message.type === "hello") {
        this.connection.onHello();
        this.reviewed = { thread: message.thread ?? MAIN_THREAD, logId: message.log_id };
      }
      const reply = this.threads.apply(message);
      if (reply) {
        // The hello of the thread just made: the page shows it.
        this.send(reply);
        if (message.type === "created") {
          const acknowledge = this.acknowledgeCreate;
          this.acknowledgeCreate = undefined;
          acknowledge?.();
        }
        this.draw();
        if (message.type === "created") this.options.onCreated(message.thread);
      } else {
        if (message.type === "thread_refused" && !this.threads.pendingCreate()) this.acknowledgeCreate = undefined;
        this.drawSoon();
      }
    };
    socket.onclose = (event: CloseEvent) => {
      if (this.socket !== socket) return;
      this.socket = undefined;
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
 * A new thread's `client_id`: random, so that no two pages share one. `getRandomValues` also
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
