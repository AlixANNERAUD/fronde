// The WebSocket to the node: pairing, hello, keepalive, reconnection and the requests.
import {
  type Credentials,
  type Device,
  type ExtensionMessage,
  MAX_FRAME_BYTES,
  type NodeRequest,
  parseMessage,
  parseRequest,
  PROTOCOL_VERSION,
  RequestError,
  socketUrl,
} from "./protocol.ts";

export const PING_MS = 20_000;
export const SILENCE_MS = 50_000;
export const RETRY_SECONDS = [1, 2, 4, 8, 16, 32, 60];

export type Status = "unpaired" | "connecting" | "connected" | "disconnected";

export interface Socket {
  send(data: string): void;
  close(): void;
  onopen: (() => void) | null;
  onmessage: ((event: { data: unknown }) => void) | null;
  onclose: (() => void) | null;
  onerror: (() => void) | null;
}

export interface RequestSignals {
  cancelled: AbortSignal;
  /** Delivers a confirmation to the current listener. */
  confirmed: EventTarget;
}

export interface ConnectionDependencies {
  socket(url: string): Socket;
  load(): Promise<{ nodeUrl: string; credentials?: Credentials }>;
  save(nodeUrl: string, credentials: Credentials): Promise<void>;
  /** Deletes the credentials and every permission: the node no longer knows this device. */
  forget(): Promise<void>;
  device(): Promise<Device>;
  handle(request: NodeRequest, signals: RequestSignals): Promise<unknown>;
  /** Hides the typed secrets in what goes to the node. Every result passes through it. */
  redact(value: unknown): unknown;
  cancel(id: string): void;
  /** The connection dropped: requests that wait for the person are discarded. */
  dropped(): void;
  /** Called with each ping. It keeps Firefox from suspending the background page. */
  alive(): void;
}

export class Connection {
  status: Status = "unpaired";
  error: string | undefined;

  private readonly dependencies: ConnectionDependencies;
  private socket: Socket | undefined;
  private retry: ReturnType<typeof setTimeout> | undefined;
  private ping: ReturnType<typeof setInterval> | undefined;
  private received = 0;
  private failures = 0;
  private readonly running = new Map<string, { cancel: AbortController; confirm: EventTarget }>();
  // Resolves when what the person gave to an earlier node is gone.
  private replaced: Promise<unknown> = Promise.resolve();

  constructor(dependencies: ConnectionDependencies) {
    this.dependencies = dependencies;
  }

  /** Connects when the extension is paired and not already connected or connecting. */
  async start(): Promise<void> {
    if (this.socket) return;
    const { nodeUrl, credentials } = await this.dependencies.load();
    if (!credentials) return this.set("unpaired", this.error);
    const device = await this.dependencies.device();
    if (this.socket) return;
    this.open(nodeUrl, { type: "hello", protocol: PROTOCOL_VERSION, device, ...credentials });
  }

  /** Sends the one-time code. Resolves once the node accepts it. */
  async pair(nodeUrl: string, code: string): Promise<void> {
    // Fails on a bad address before anything is dropped.
    socketUrl(nodeUrl);
    const device = await this.dependencies.device();
    const earlier = (await this.dependencies.load()).credentials;
    this.close();
    const accepted = new Promise<void>((resolve, reject) => {
      const message: ExtensionMessage = {
        type: "pair",
        protocol: PROTOCOL_VERSION,
        code: code.replace(/\s+/g, ""),
        device,
      };
      this.open(nodeUrl, message, (problem) => (problem ? reject(new Error(problem)) : resolve()));
    });
    await accepted.catch((error: unknown) => {
      // The earlier pairing still holds.
      if (earlier) void this.start();
      throw error;
    });
  }

  async unpair(): Promise<void> {
    if (this.status === "connected") this.send({ type: "unpair" });
    this.close();
    await this.dependencies.forget();
    this.set("unpaired");
  }

  private open(nodeUrl: string, first: ExtensionMessage, paired?: (problem?: string) => void): void {
    clearTimeout(this.retry);
    let socket: Socket;
    try {
      socket = this.dependencies.socket(socketUrl(nodeUrl));
    } catch (error) {
      this.set("disconnected", String(error));
      paired?.(String(error));
      return;
    }
    this.socket = socket;
    this.set("connecting", this.error);
    this.received = Date.now();
    let settle = paired;
    const settled = (problem?: string): void => {
      settle?.(problem);
      settle = undefined;
    };
    const lost = (): void => {
      if (this.socket !== socket) return settled(this.error ?? "La connexion a échoué.");
      this.close();
      const message = this.error ?? "Le nœud Fronde ne répond pas.";
      // A pairing code works once: the person starts again.
      if (settle) {
        this.set("unpaired", message);
        settled(message);
        return;
      }
      this.set("disconnected", message);
      const seconds = RETRY_SECONDS[Math.min(this.failures, RETRY_SECONDS.length - 1)]!;
      this.failures++;
      this.retry = setTimeout(() => void this.start(), seconds * 1000);
    };
    socket.onopen = () => this.send(first);
    socket.onclose = lost;
    socket.onerror = lost;
    socket.onmessage = (event) => {
      if (this.socket !== socket) return;
      this.received = Date.now();
      void this.receive(event.data, nodeUrl, settled);
    };
    this.ping = setInterval(() => {
      this.dependencies.alive();
      if (Date.now() - this.received > SILENCE_MS) lost();
      else if (this.status === "connected") this.send({ type: "ping" });
    }, PING_MS);
  }

  private close(): void {
    clearInterval(this.ping);
    clearTimeout(this.retry);
    const socket = this.socket;
    this.socket = undefined;
    for (const { cancel } of this.running.values()) cancel.abort();
    this.running.clear();
    if (!socket) return;
    socket.onopen = socket.onmessage = null;
    socket.onclose = socket.onerror = null;
    socket.close();
    this.dependencies.dropped();
  }

  private async receive(frame: unknown, nodeUrl: string, settled: (problem?: string) => void): Promise<void> {
    const message = parseMessage(frame);
    if (!message) return;
    switch (message["type"]) {
      case "paired": {
        const { device_id, device_token } = message;
        if (typeof device_id !== "string" || typeof device_token !== "string") return;
        // What the person allowed was for the earlier node.
        this.replaced = this.dependencies.load().then(({ credentials }) => credentials && this.dependencies.forget());
        // Connected first: the socket must not be judged while the token is saved.
        this.connected();
        await this.replaced;
        await this.dependencies.save(nodeUrl, { device_id, device_token });
        settled();
        return;
      }
      case "welcome":
        return this.connected();
      case "pong":
        return;
      case "refused":
        return this.refused(String(message["reason"]), settled);
      case "revoked":
        this.close();
        await this.dependencies.forget();
        return this.set("unpaired", "Ton nœud Fronde a retiré cet appareil.");
      case "cancel": {
        const id = String(message["id"]);
        this.running.get(id)?.cancel.abort();
        return this.dependencies.cancel(id);
      }
      case "confirm_sign_in":
        this.running.get(String(message["id"]))?.confirm.dispatchEvent(new Event("confirm"));
        return;
      default:
        if (this.status === "connected" && typeof message["id"] === "string") {
          await this.answer(message["id"], message);
        }
    }
  }

  private async refused(reason: string, settled: (problem?: string) => void): Promise<void> {
    if (reason === "bad_code") {
      const problem = "Code refusé : faux, déjà utilisé ou expiré.";
      this.close();
      this.set("unpaired", problem);
      return settled(problem);
    }
    if (reason === "unknown_device") {
      this.close();
      await this.dependencies.forget();
      this.set("unpaired", "Ton nœud Fronde ne connaît plus cet appareil : appaire-le de nouveau.");
      return settled(this.error);
    }
    const problem = "Ton nœud Fronde parle une autre version : mets à jour le nœud ou l'extension.";
    this.close();
    this.set("disconnected", problem);
    settled(problem);
    this.retry = setTimeout(() => void this.start(), RETRY_SECONDS.at(-1)! * 1000);
  }

  private connected(): void {
    this.failures = 0;
    this.set("connected");
  }

  private async answer(id: string, message: Record<string, unknown>): Promise<void> {
    const socket = this.socket;
    const cancel = new AbortController();
    const confirm = new EventTarget();
    this.running.set(id, { cancel, confirm });
    let result: ExtensionMessage;
    try {
      await this.replaced;
      if (cancel.signal.aborted) {
        if (this.socket === socket) this.running.delete(id);
        return;
      }
      const value = await this.dependencies.handle(parseRequest(message), {
        cancelled: cancel.signal,
        confirmed: confirm,
      });
      result = { type: "result", id, ok: true, value: value ?? {} };
    } catch (error) {
      const known = error instanceof RequestError ? error : new RequestError("failed", String(error));
      result = { type: "result", id, ok: false, error: { code: known.code, message: known.message } };
      if (known.origin !== undefined) result.error.origin = known.origin;
    }
    // A result belongs to the connection that asked.
    if (this.socket !== socket) return;
    this.running.delete(id);
    if (!cancel.signal.aborted) this.send(result);
  }

  private send(message: ExtensionMessage): void {
    // The one place where results are serialized: nothing a page showed leaves around it.
    if (message.type === "result") {
      const { redact } = this.dependencies;
      if (message.ok) message = { ...message, value: redact(message.value) };
      else {
        // The code is the extension's own word, and the node acts on it.
        const { code, ...shown } = message.error;
        message = { ...message, error: { code, ...(redact(shown) as typeof shown) } };
      }
    }
    let frame = JSON.stringify(message);
    if (message.type === "result" && frame.length > MAX_FRAME_BYTES / 2) {
      // Characters can take several bytes: measure the long frames.
      if (new TextEncoder().encode(frame).length > MAX_FRAME_BYTES) {
        const error = { code: "too_large" as const, message: "The result is too large: ask for less." };
        frame = JSON.stringify({ type: "result", id: message.id, ok: false, error });
      }
    }
    this.socket?.send(frame);
  }

  private set(status: Status, error?: string): void {
    this.status = status;
    this.error = error;
  }
}
