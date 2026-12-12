import { useLayoutEffect, useRef, useState } from "react";
import { useLanguage } from "../Language";
import { localDictation, type DictationState } from "../model/dictation";
import { Mic, Square, X } from "./icons";
import { Button } from "./primitives";

/** The recognizer can amend only this editor, never submit it or touch its attachments. */
export function useDictation(connection: AbortSignal | undefined, write: (text: string) => void) {
  const { language, t: { dictation: labels } } = useLanguage();
  const field = useRef<HTMLTextAreaElement>(null);
  const speech = useRef<ReturnType<typeof localDictation>>(undefined);
  const [state, setState] = useState<DictationState | "confirm">();

  useLayoutEffect(() => {
    if (!connection || connection.aborted) return;
    const voice = localDictation(language, setState);
    if (!voice) return;
    speech.current = voice;
    void voice.check();
    const listeners = new AbortController();
    const { signal } = listeners;
    const cancel = () => voice.cancel();
    const close = () => {
      listeners.abort();
      voice.dispose();
      speech.current = undefined;
      setState(undefined);
    };
    connection.addEventListener("abort", close, { signal });
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState !== "visible") cancel();
    }, { signal });
    window.addEventListener("pagehide", cancel, { signal });
    window.addEventListener("popstate", cancel, { signal });
    return close;
  }, [language, connection]);

  function cancel() {
    speech.current?.cancel();
  }

  function dictate() {
    const input = field.current;
    if (!input || connection?.aborted) return;
    const original = input.value;
    // Do not delete the selection. Place the transcript after it.
    const at = input.selectionEnd;
    speech.current?.start((text) => {
      if (field.current !== input || input.value !== original || connection?.aborted) return;
      const before = original.slice(0, at);
      const after = original.slice(at);
      const left = before && !/[\s'’(]$/.test(before) ? " " : "";
      const separator = language === "fr" ? /^[\s.,)]/ : /^[\s.,;:!?)]/;
      const right = after && !separator.test(after) ? " " : "";
      input.setRangeText(left + text + right, at, at, "end");
      write(input.value);
      const caret = at + left.length + text.length;
      input.setSelectionRange(caret, caret);
    });
  }

  if (!state) return { field, cancel };
  const error = state === "denied" || state === "silent" || state === "timeout" || state === "unavailable";
  const ready = state === "ready" || state === "enabled";
  // Never reuse a pending Cancel click for Stop or for a new microphone request.
  const label = ready ? labels.ready : state === "setup" ? labels.setup
    : error || state === "enabling" ? labels.dismiss : labels.cancel;
  return {
    field,
    cancel,
    button: (
      <Button
        key={label}
        autoFocus={state === "opening"}
        variant="ghost"
        size="icon"
        title={label}
        aria-label={label}
        onClick={() => {
          if (state === "setup") setState("confirm");
          else if (ready) dictate();
          else cancel();
        }}
      >
        {ready || state === "setup" ? <Mic /> : <X />}
      </Button>
    ),
    notice: state !== "setup" && state !== "ready" && (
      <div className="flex flex-wrap items-center gap-1 px-2 pb-1 text-xs">
        <p role={error ? "alert" : "status"} className="min-w-32 flex-1 pl-1">{labels[state]}</p>
        {state === "confirm" && (
          <Button
            size="small"
            variant="outline"
            autoFocus
            onKeyDown={(event) => { if (event.repeat) event.preventDefault(); }}
            onClick={() => speech.current?.check(true)}
          >
            {labels.enable}
          </Button>
        )}
        {state === "listening" && (
          <Button size="small" variant="outline" onClick={() => speech.current?.stop()}>
            <Square className="size-3! fill-current text-destructive" />
            {labels.stop}
          </Button>
        )}
      </div>
    ),
  };
}
