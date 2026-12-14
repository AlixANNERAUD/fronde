// The message box: Enter sends, Shift+Enter adds a line; Stop while a turn runs. Files come by
// paste, by drag and drop, or by the paperclip button. Quotes of the agent go with the message.

import { useRef, useState, useSyncExternalStore, type ClipboardEvent, type DragEvent, type KeyboardEvent, type ReactNode } from "react";
import { useLanguage } from "../Language";
import { pasteFiles, type DraftFiles } from "../model/files";
import { MAX_QUOTES, quoteMessage, type DraftQuotes } from "../model/quote";
import { trim } from "../protocol/check";
import type { Attachment } from "../protocol/generated";
import type { ChatStatus } from "../session";
import { DraftChips, FileNotices } from "./Files";
import { ArrowUp, Paperclip, Square } from "./icons";
import { QuoteChips } from "./Quotes";
import { useDictation } from "./useDictation";
import { Button, cn, Spinner } from "./primitives";

type Props = {
  running: boolean;
  status: ChatStatus;
  socketSignal: AbortSignal | undefined;
  /** The provider/model controls belong to the same bar as Send. */
  controls?: ReactNode;
  /** A missing selection must not silently fall back to another destination. */
  blocked?: boolean;
  placeholder: string;
  /** The draft the page kept for this chat. */
  draft: string;
  onDraft: (text: string) => void;
  files: DraftFiles;
  /** Uploads use HTTP and can continue through a socket reconnect after the first hello. */
  canAttach: boolean;
  quotes: DraftQuotes;
  /** The most bytes one file may have, once the server said it. */
  fileLimit: number | undefined;
  /** Only the page's receipt callback clears the draft and files. */
  onSubmit: (text: string, files: Attachment[]) => void;
  onStop: () => void;
};

export function Composer(props: Props) {
  const { t } = useLanguage();
  const { running, status, onDraft, files, quotes } = props;
  const [draft, setDraft] = useState(props.draft);
  const [dragging, setDragging] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  useSyncExternalStore(files.subscribe, files.snapshot);
  useSyncExternalStore(quotes.subscribe, quotes.snapshot);
  const open = status === "open";
  const empty = trim(draft) === "" && files.items.length === 0 && quotes.items.length === 0;
  // A history reset replaces the last quote with a warning that still shares the file list's space.
  const sharedContext = quotes.items.length > 0 || (quotes.notice !== undefined && files.items.length > 0);
  // The message waits for its uploads, and a failed one has to be removed first.
  const waiting = files.uploading || files.failed || props.blocked;
  const write = (text: string) => {
    setDraft(text);
    onDraft(text);
  };
  const dictation = useDictation(open ? props.socketSignal : undefined, write);
  const submit = () => {
    // The server refuses a message while a turn runs: the draft stays for later.
    if (running || !open || waiting || empty) return;
    dictation.cancel();
    props.onSubmit(quoteMessage(quotes.items, trim(draft)), files.attachments());
  };
  const keys = (event: KeyboardEvent) => {
    if (event.currentTarget === dictation.field.current) dictation.escape?.(event);
    // Enter while an input method composes confirms the text; it does not send.
    if (event.key !== "Enter" || event.shiftKey || event.nativeEvent.isComposing) return;
    event.preventDefault();
    // Holding Enter on a dictation control can move the repeating key to this editor.
    if (!event.repeat) submit();
  };
  const add = (added: ArrayLike<File>) => {
    if (props.canAttach) files.add(Array.from(added), props.fileLimit);
  };
  const paste = (event: ClipboardEvent) => {
    const data = event.clipboardData;
    const pasted = Array.from(data.files);
    if (!pasteFiles(pasted, data.getData("text/plain"))) return;
    event.preventDefault();
    add(pasted);
  };
  const carriesFiles = (event: DragEvent) => event.dataTransfer.types.includes("Files");
  const over = (event: DragEvent) => {
    if (!carriesFiles(event)) return;
    event.preventDefault();
    setDragging(props.canAttach);
  };
  const drop = (event: DragEvent) => {
    if (!carriesFiles(event)) return;
    event.preventDefault();
    setDragging(false);
    add(event.dataTransfer.files);
  };
  return (
    <div
      onDragEnter={over}
      onDragOver={over}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
      }}
      onDrop={drop}
      className={cn(
        "mx-auto flex max-w-3xl flex-col overflow-hidden rounded-md border border-input shadow-xs focus-within:border-ring focus-within:ring-[3px] focus-within:ring-ring/50 dark:bg-input/30",
        dragging && "border-ring ring-[3px] ring-ring/50",
      )}
    >
      <div className={sharedContext ? "draft-context" : "contents"}>
        {quotes.items.length > 0 && <QuoteChips quotes={quotes} onKeyDown={keys} />}
        {quotes.notice !== undefined && (
          <p role="alert" className="px-3 pt-2 text-xs text-destructive">
            {quotes.notice === "limit" ? t.quoteLimit(MAX_QUOTES) : t.quotesRemoved}
          </p>
        )}
        {files.items.length > 0 && <DraftChips files={files.items} onRemove={(key) => files.remove(key)} />}
      </div>
      {files.notices.length > 0 && <FileNotices notices={files.notices} />}
      <textarea
        id="message"
        ref={dictation.field}
        value={draft}
        placeholder={props.placeholder}
        aria-label="Message"
        onChange={(event) => {
          dictation.cancel();
          write(event.target.value);
        }}
        onCompositionStart={dictation.cancel}
        onKeyDown={keys}
        onPaste={paste}
        // 16 px at least on phones, or iOS zooms in on focus.
        className="field-sizing-content max-h-48 min-h-13 w-full resize-none bg-transparent p-3 text-base outline-none placeholder:text-muted-foreground md:text-sm"
      />
      {status === "reconnecting" ? (
        <p role="status" className="flex items-center gap-2 px-3 pb-2 text-xs text-muted-foreground">
          <Spinner className="size-3" />
          {t.reconnecting}
        </p>
      ) : files.uploading ? (
        <p role="status" className="flex items-center gap-2 px-3 pb-2 text-xs text-muted-foreground">
          <Spinner className="size-3" />
          {t.uploadingFiles}
        </p>
      ) : files.failed ? (
        <p className="draft-failure-hint px-3 pb-2 text-xs text-muted-foreground">{t.removeFailedFiles}</p>
      ) : null}
      {dictation.notice}
      <div className={cn("composer-actions flex items-center gap-1 border-t p-2", dictation.button && "max-sm:px-1")}>
        <Button variant="ghost" size="icon" aria-label={t.attachFiles} disabled={!props.canAttach} onClick={() => picker.current?.click()}>
          <Paperclip />
        </Button>
        {dictation.button}
        <input
          ref={picker}
          type="file"
          disabled={!props.canAttach}
          multiple
          hidden
          data-testid="files"
          onChange={(event) => {
            if (event.target.files) add(event.target.files);
            // The same file may be picked again.
            event.target.value = "";
          }}
        />
        <div className="ml-auto flex min-w-0 items-center gap-1">{props.controls}</div>
        {running ? (
          <Button variant="outline" size="small" disabled={!open} aria-label="Stop" onClick={props.onStop}>
            <Square className="size-3! fill-current" />
            Stop
          </Button>
        ) : (
          <Button
            size="icon"
            className="rounded-full"
            disabled={!open || waiting || empty}
            aria-label={t.send}
            onKeyDown={(event) => {
              // A native button also clicks on Shift+Enter, unlike the editor.
              if (event.key === "Enter" && event.repeat) event.preventDefault();
            }}
            onClick={submit}
          >
            <ArrowUp />
          </Button>
        )}
      </div>
    </div>
  );
}
