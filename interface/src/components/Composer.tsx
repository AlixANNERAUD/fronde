// The message box: Enter sends, Shift+Enter adds a line; Stop while a turn runs.

import { useState, type KeyboardEvent } from "react";
import { trim } from "../protocol/check";
import type { Status } from "../session";
import { ArrowUp, Square } from "./icons";
import { Button, Spinner } from "./primitives";

type Props = {
  running: boolean;
  status: Status;
  /** A new thread's first message, which cannot be sent twice while the server makes it. */
  creating: boolean;
  placeholder: string;
  /** The draft the page kept for this chat. */
  draft: string;
  onDraft: (text: string) => void;
  /** False when the message did not go out: the draft stays. */
  onSubmit: (text: string) => boolean;
  onStop: () => void;
};

export function Composer(props: Props) {
  const { running, status, creating, onDraft } = props;
  const [draft, setDraft] = useState(props.draft);
  const open = status === "open";
  const write = (text: string) => {
    setDraft(text);
    onDraft(text);
  };
  const submit = () => {
    // The server refuses a message while a turn runs: the draft stays for later.
    if (running || !open || creating) return;
    const text = trim(draft);
    if (text !== "" && props.onSubmit(text)) write("");
  };
  const keys = (event: KeyboardEvent) => {
    // Enter while an input method composes confirms the text; it does not send.
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    submit();
  };
  return (
    <div className="mx-auto flex max-w-3xl flex-col overflow-hidden rounded-md border border-input shadow-xs focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 dark:bg-input/30">
      <textarea
        id="message"
        value={draft}
        placeholder={props.placeholder}
        aria-label="Message"
        onChange={(event) => write(event.target.value)}
        onKeyDown={keys}
        // 16 px at least on phones, or iOS zooms in on focus.
        className="field-sizing-content max-h-48 min-h-13 w-full resize-none bg-transparent p-3 text-base outline-none placeholder:text-muted-foreground md:text-sm"
      />
      <div className="flex items-center justify-between gap-1 border-t p-2">
        {status === "reconnecting" ? (
          <p role="status" className="flex items-center gap-2 px-1 text-xs text-muted-foreground">
            <Spinner className="size-3" />
            Reconnexion…
          </p>
        ) : (
          <span />
        )}
        {running ? (
          <Button variant="outline" size="small" disabled={!open} aria-label="Stop" onClick={props.onStop}>
            <Square className="size-3! fill-current" />
            Stop
          </Button>
        ) : (
          <Button
            size="icon"
            className="rounded-full"
            disabled={!open || creating || trim(draft) === ""}
            aria-label="Envoyer"
            onClick={submit}
          >
            <ArrowUp />
          </Button>
        )}
      </div>
    </div>
  );
}
