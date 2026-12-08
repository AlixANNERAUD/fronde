import type { ClientMsg } from "./protocol/generated";

/** Sends to the server; false when the message did not go out, the socket being closed. */
export type Send = (message: ClientMsg) => boolean;

/** Gives the focus to the element `id`, once the page has drawn it. */
export function focusSoon(id: string): void {
  setTimeout(() => document.getElementById(id)?.focus());
}
