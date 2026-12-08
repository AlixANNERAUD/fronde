// The WebSocket's life as a state machine: it says what to do, the session does it (timers,
// sockets, navigation).

import { CLOSE_SIGNED_OUT } from "../protocol/generated";

const FIRST_DELAY = 1_000;
const MAX_DELAY = 30_000;

export type State = "connecting" | "open" | "retrying" | "signed_out";

export type Action = { type: "retry"; delay: number } | { type: "sign_in" };

export class Connection {
  state: State = "connecting";
  private failures = 0;

  onOpen(): void {
    this.state = "open";
  }

  /**
   * The server's hello arrived: only now is the connection healthy, so the backoff starts over.
   * Opening alone proves nothing behind a proxy or a backend that closes at once.
   */
  onHello(): void {
    this.failures = 0;
  }

  /** The socket closed, or never opened, with this close code. */
  onClose(code: number): Action {
    if (code === CLOSE_SIGNED_OUT || this.state === "signed_out") {
      this.state = "signed_out";
      return { type: "sign_in" };
    }
    this.failures += 1;
    this.state = "retrying";
    const doubling = Math.min(this.failures - 1, 5);
    return { type: "retry", delay: Math.min(FIRST_DELAY * 2 ** doubling, MAX_DELAY) };
  }

  /** The retry timer fired: true when a socket must open now. */
  onRetry(): boolean {
    const waiting = this.state === "retrying";
    if (waiting) this.state = "connecting";
    return waiting;
  }

  /** The page became visible: true when a waiting retry happens now instead. */
  onVisible(): boolean {
    if (this.state !== "retrying") return false;
    this.state = "connecting";
    // The phone just woke: the old failures say nothing about the network now.
    this.failures = 0;
    return true;
  }
}
