// Quoting the agent: the button beside a selection of its reply, and the chips of the quotes that
// the message being written carries.

import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { useLanguage } from "../Language";
import { MAX_COMMENT, quotable, quotedPassage, type DraftQuote, type DraftQuotes, type Passage } from "../model/quote";
import { X } from "./icons";
import { Button, Input } from "./primitives";

type Target = { host: Element; passage: Passage; top: number; left: number };

const HEIGHT = 44;
const GAP = 8;
/** A tap on the button may end the selection before it clicks: the button stays this long. */
const LINGER = 300;

/** Where the button goes in `host`: under the selection, above it when the view ends there. */
function place(host: Element, range: Range, width: number): { top: number; left: number } {
  // jsdom draws nothing, and has no rectangle for a range.
  const rect = range.getBoundingClientRect?.() ?? new DOMRect();
  const box = host.getBoundingClientRect();
  const view = host.closest("[data-quote-view]")?.getBoundingClientRect();
  const below = rect.bottom + GAP;
  const top = view && view.height > 0 && below + HEIGHT > view.bottom ? rect.top - HEIGHT - GAP : below;
  const left = Math.min(rect.left + rect.width / 2 - width / 2 - box.left, box.width - width);
  return { top: top - box.top, left: Math.max(left, 0) };
}

/**
 * « Citer » beside a selection inside an agent's message. It is put after that message in the
 * page, and the Tab that follows a selection goes to it, past the message's own links and
 * buttons.
 */
export function QuoteButton({ onQuote, onAside }: {
  onQuote: (passage: Passage) => void;
  /** Across conversations, never pass the surrounding text or the log position. */
  onAside?: (text: string) => void;
}) {
  const [target, setTarget] = useState<Target>();
  const button = useRef<HTMLButtonElement>(null);
  const width = onAside ? 152 : 72;
  useEffect(() => {
    let pressed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = () => {
      clearTimeout(timer);
      // A mouse selection still being drawn: the button would sit under the pointer.
      if (pressed) return;
      const found = quotable(document.getSelection());
      const passage = found && quotedPassage(found.root, found.range);
      if (!found || !passage?.text) {
        timer = setTimeout(() => {
          if (!button.current?.parentElement?.contains(document.activeElement)) setTarget(undefined);
        }, LINGER);
        return;
      }
      const host = found.root.closest("li") ?? found.root;
      setTarget({ host, passage, ...place(host, found.range, width) });
    };
    const down = (event: PointerEvent) => {
      if (event.pointerType !== "mouse" || button.current?.parentElement?.contains(event.target as Node)) return;
      pressed = true;
      setTarget(undefined);
    };
    const up = () => {
      if (!pressed) return;
      pressed = false;
      read();
    };
    const keys = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") setTarget(undefined);
      if (event.key !== "Tab" || event.shiftKey || !button.current) return;
      // Only from the message or from nowhere: a Tab in a field of the page stays its own.
      const focused = document.activeElement;
      const actions = button.current.parentElement;
      if (actions?.contains(focused) || (focused !== document.body && !actions?.parentElement?.contains(focused))) return;
      event.preventDefault();
      button.current.focus();
    };
    document.addEventListener("selectionchange", read);
    document.addEventListener("pointerdown", down);
    document.addEventListener("pointerup", up);
    document.addEventListener("pointercancel", up);
    document.addEventListener("keydown", keys);
    return () => {
      clearTimeout(timer);
      document.removeEventListener("selectionchange", read);
      document.removeEventListener("pointerdown", down);
      document.removeEventListener("pointerup", up);
      document.removeEventListener("pointercancel", up);
      document.removeEventListener("keydown", keys);
    };
  }, [width]);
  if (!target) return null;
  const clear = () => {
    document.getSelection()?.removeAllRanges();
    setTarget(undefined);
  };
  return createPortal(
    <div
      className="absolute z-10 flex gap-1 rounded-md bg-popover shadow-md select-none"
      style={{ top: target.top, left: target.left }}
      // The selection stays while the pointer presses the button.
      onMouseDown={(event) => event.preventDefault()}
    >
      <Button
        ref={button}
        variant="outline"
        size="small"
        aria-label="Citer la sélection"
        onClick={() => {
          onQuote(target.passage);
          clear();
        }}
      >
        Citer
      </Button>
      {onAside && (
        <Button
          variant="outline"
          size="small"
          aria-label="Ouvrir un aparté avec la sélection"
          onClick={() => {
            onAside(target.passage.text);
            clear();
          }}
        >
          Aparté
        </Button>
      )}
    </div>,
    target.host,
  );
}

type ChipProps = {
  quotes: DraftQuotes;
  /** The message box's keys: Enter in a comment sends too. */
  onKeyDown: (event: KeyboardEvent) => void;
};

/** The quotes of the message being written, each with its comment and a button that removes it. */
export function QuoteChips({ quotes, onKeyDown }: ChipProps) {
  const { t } = useLanguage();
  return (
    <ul aria-label={t.draftQuotes.list} className="flex max-h-48 flex-col gap-2 overflow-y-auto px-2 pt-2">
      {quotes.items.map((quote, index) => (
        <QuoteChip key={quote.key} quote={quote} number={index + 1} quotes={quotes} onKeyDown={onKeyDown} />
      ))}
    </ul>
  );
}

function QuoteChip({ quote, number, quotes, onKeyDown }: ChipProps & { quote: DraftQuote; number: number }) {
  const { t } = useLanguage();
  const field = useRef<HTMLInputElement>(null);
  // Added from the button, which is gone: the focus goes to what comes next, the comment.
  useEffect(() => {
    if (quotes.takeFocus(quote.key)) field.current?.focus();
  }, [quotes, quote.key]);
  return (
    <li className="flex items-start gap-1 rounded-md border bg-background p-1 text-xs">
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <blockquote className="line-clamp-2 border-s-3 ps-2 wrap-break-word text-muted-foreground">
          {quote.text}
        </blockquote>
        <Input
          ref={field}
          aria-label={t.draftQuotes.comment(number)}
          placeholder={t.draftQuotes.placeholder}
          maxLength={MAX_COMMENT}
          value={quote.comment}
          onChange={(event) => quotes.comment(quote.key, event.target.value)}
          onKeyDown={onKeyDown}
          // 16 px text on a phone, or iOS zooms in on focus.
          className="h-11 md:h-8"
        />
      </div>
      <button
        type="button"
        aria-label={t.draftQuotes.remove(number)}
        onClick={() => quotes.remove(quote.key)}
        className="flex size-11 shrink-0 items-center justify-center rounded-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 md:size-7"
      >
        <X className="size-4" />
      </button>
    </li>
  );
}
