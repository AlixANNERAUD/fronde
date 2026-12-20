import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { useLanguage } from "../Language";
import { localDictation, type DictationState } from "../model/dictation";
import { Mic, Square, X } from "./icons";
import { Button } from "./primitives";

const failed = (state?: DictationState | "confirm") =>
  state === "denied" || state === "silent" || state === "timeout" || state === "unavailable";

/** The recognizer can amend only this editor, never submit it or touch its attachments. */
export function useDictation(connection: AbortSignal | undefined, write: (text: string) => void) {
  const { language, t: { dictation: labels } } = useLanguage();
  const composer = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const control = useRef<HTMLButtonElement>(null);
  const stop = useRef<HTMLButtonElement>(null);
  const speech = useRef<ReturnType<typeof localDictation>>(undefined);
  const [state, setState] = useState<DictationState | "confirm">();

  function owns(input: HTMLTextAreaElement | null): input is HTMLTextAreaElement {
    const focused = document.activeElement;
    return !!input?.isConnected && input === field.current && connection?.aborted === false &&
      document.visibilityState === "visible" && document.hasFocus() &&
      !input.closest("[hidden], [inert], [aria-hidden=true]") &&
      input.checkVisibility?.({ visibilityProperty: true, opacityProperty: true }) !== false &&
      focused !== null && (focused === input || focused === control.current || focused === stop.current);
  }

  useLayoutEffect(() => {
    if (!connection || connection.aborted) return;
    const input = field.current;
    const voice = localDictation(language, (next) => {
      // Stop disappears while final words are pending. Keep Escape reachable on Cancel.
      if (next === "finishing" && document.activeElement === stop.current && owns(input)) {
        control.current?.focus({ preventScroll: true });
      } else if (failed(next) && owns(input)) input.focus({ preventScroll: true });
      setState(next);
    });
    if (!voice) return;
    speech.current = voice;
    void voice.check();
    const listeners = new AbortController();
    const { signal } = listeners;
    const cancel = () => voice.cancel();
    const owner = composer.current;
    // Permission prompts can blur the page. Only a new page focus target proves the user left.
    document.addEventListener("focus", (event) => {
      if (owner && event.target instanceof Element && !owner.contains(event.target)) voice.cancelPhrase();
    }, { capture: true, signal });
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

  function dismiss() {
    const input = field.current;
    cancel();
    if (owns(input)) input.focus({ preventScroll: true });
  }

  function escape(event: KeyboardEvent) {
    if (event.key !== "Escape" || event.defaultPrevented || event.nativeEvent.isComposing ||
        (state !== "opening" && state !== "listening" && state !== "finishing")) return;
    event.preventDefault();
    event.stopPropagation();
    dismiss();
  }

  function keys(event: KeyboardEvent) {
    if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
    else escape(event);
  }

  function dictate() {
    const input = field.current;
    if (!input || connection?.aborted) return;
    const { value: original, selectionStart: from, selectionEnd: at, selectionDirection: direction } = input;
    speech.current?.start((text) => {
      if (!owns(input) || input.value !== original) return;
      // A new selection is an edit in progress. Return to it without inserting at the old caret.
      const directionChanged = from !== at && input.selectionDirection !== direction;
      if (input.selectionStart !== from || input.selectionEnd !== at || directionChanged) {
        input.focus({ preventScroll: true });
        return;
      }
      const before = original.slice(0, at);
      const after = original.slice(at);
      const left = before && !/[\s'’(]$/.test(before) ? " " : "";
      const separator = language === "fr" ? /^[\s.,)]/ : /^[\s.,;:!?)]/;
      const right = after && !separator.test(after) ? " " : "";
      // setRangeText bypasses React's value tracking, losing an edit back to the original text.
      input.value = before + left + text + right + after;
      write(input.value);
      const caret = at + left.length + text.length;
      input.setSelectionRange(caret, caret);
      input.focus({ preventScroll: true });
    });
  }

  if (!state) return { composer, field, cancel };
  const error = failed(state);
  const ready = state === "ready" || state === "enabled";
  // Never reuse a pending Cancel click for Stop or for a new microphone request.
  const label = ready ? labels.ready : state === "setup" ? labels.setup
    : error || state === "enabling" ? labels.dismiss : labels.cancel;
  return {
    composer,
    field,
    cancel,
    escape,
    button: (
      <Button
        key={label}
        ref={control}
        autoFocus={state === "opening"}
        variant="ghost"
        size="icon"
        title={label}
        aria-label={label}
        onKeyDown={keys}
        onClick={() => {
          if (state === "setup") setState("confirm");
          else if (ready) dictate();
          else dismiss();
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
            onKeyDown={keys}
            onClick={() => speech.current?.check(true)}
          >
            {labels.enable}
          </Button>
        )}
        {state === "listening" && (
          <Button ref={stop} size="small" variant="outline" onKeyDown={keys} onClick={() => speech.current?.stop()}>
            <Square className="size-3! fill-current text-destructive" />
            {labels.stop}
          </Button>
        )}
      </div>
    ),
  };
}
