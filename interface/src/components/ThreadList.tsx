// The thread list: one row per conversation, the newest first, each sub-agent's thread under its
// parent, the archived ones folded apart; and each thread's menu, to rename or archive it.

import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { activity, archive, indicator, rename, type Indicator, type ListRow } from "../model/threads";
import { focusSoon, type Send } from "../page";
import type { ThreadId } from "../protocol/generated";
import { Archive, ArchiveRestore, Check, ChevronRight, EllipsisVertical, Pencil, Plus, X } from "./icons";
import { PlaceLink } from "./PlaceLink";
import { Badge, Button, buttonClass, Input, Spinner } from "./primitives";

/** The id of thread `id`'s link in the list. */
const linkId = (id: ThreadId) => `tl-${id}`;

type Props = {
  rows: ListRow[];
  archived: ListRow[];
  /** The thread the page shows, if any. */
  current: ThreadId | undefined;
  /** The socket is open, so actions can be sent. */
  open: boolean;
  send: Send;
  onFold: (id: ThreadId, folded: boolean) => void;
};

export function ThreadList({ rows, archived, current, open, send, onFold }: Props) {
  return (
    <nav aria-label="Conversations" className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto p-2">
      <PlaceLink place={{ view: "new" }} id="thread-new" className={buttonClass({ variant: "outline" })}>
        <Plus />
        Nouvelle
      </PlaceLink>
      <Rows rows={rows} current={current} open={open} send={send} onFold={onFold} />
      {archived.length > 0 && (
        <details className="mt-2">
          <summary className="flex min-h-11 cursor-pointer items-center rounded-md px-3 text-sm font-medium text-muted-foreground hover:bg-accent">
            Archivées ({archived.length})
          </summary>
          <Rows rows={archived} current={current} open={open} send={send} onFold={onFold} />
        </details>
      )}
    </nav>
  );
}

function Rows({ rows, current, open, send, onFold }: Omit<Props, "archived">) {
  return (
    <ul className="flex flex-col gap-0.5">
      {rows.map((row, index) => (
        <ThreadRow
          key={row.summary.id}
          row={row}
          current={current === row.summary.id}
          previous={rows[index - 1]?.summary.id}
          next={rows[index + 1]?.summary.id}
          open={open}
          send={send}
          onFold={onFold}
        />
      ))}
    </ul>
  );
}

type RowProps = {
  row: ListRow;
  current: boolean;
  previous: ThreadId | undefined;
  next: ThreadId | undefined;
  open: boolean;
  send: Send;
  onFold: Props["onFold"];
};

/** The state of a thread, at the end of its title line. */
function State({ state }: { state: Indicator }) {
  const plain = "ms-auto flex shrink-0 items-center gap-1 text-xs";
  switch (state) {
    case "waiting":
      return <Badge className="ms-auto">Attend ta réponse</Badge>;
    case "running":
      return (
        <span className={`${plain} text-muted-foreground`}>
          <Spinner className="size-3" />
          En cours
        </span>
      );
    case "queued":
      return <span className={`${plain} text-muted-foreground`}>En file</span>;
    case "failed":
      return <span className={`${plain} text-destructive`}>Échec</span>;
    case "new":
      return (
        <span className={plain}>
          <span className="size-2 rounded-full bg-primary" aria-hidden="true" />
          <span className="sr-only">Nouveau</span>
        </span>
      );
  }
}

/** One thread: title, state, last activity, agent; arrow keys move to the next or previous. */
function ThreadRow({ row, current, previous, next, open, send, onFold }: RowProps) {
  const [renaming, setRenaming] = useState(false);
  const { summary, depth, see } = row;
  const { id } = summary;
  const state = indicator(row, current);
  // The open thread is seen, and so is what it gets while open, but only in a tab in view.
  useEffect(() => {
    if (!current) return;
    const look = () => {
      if (document.visibilityState === "visible") see();
    };
    look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  });
  // Each level of sub-agents one step further in, before the column of the fold buttons.
  const indent = { marginInlineStart: `${1.25 * depth}rem` };
  const move = (event: KeyboardEvent) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    const to = event.key === "ArrowDown" ? next : previous;
    if (to !== undefined) document.getElementById(linkId(to))?.focus();
  };
  if (renaming) {
    return (
      <li className="flex items-center gap-1">
        <div className="min-w-0 flex-1 pl-7" style={indent}>
          <Renamer
            fieldId={`tl-${id}-title`}
            id={id}
            title={summary.title}
            open={open}
            send={send}
            onDone={() => {
              setRenaming(false);
              focusSoon(linkId(id));
            }}
          />
        </div>
      </li>
    );
  }
  return (
    <li className="flex items-center gap-1">
      <span className="flex w-6 shrink-0" style={indent}>
        {row.descendants > 0 && (
          <Button
            variant="ghost"
            size="small"
            className="w-6 px-0 md:h-11"
            aria-label={row.folded ? "Afficher les sous-agents" : "Masquer les sous-agents"}
            aria-expanded={!row.folded}
            disabled={row.holdsCurrent}
            onClick={() => onFold(id, !row.folded)}
          >
            <ChevronRight className={row.folded ? undefined : "rotate-90"} />
          </Button>
        )}
      </span>
      <PlaceLink
        place={{ view: "thread", id }}
        id={linkId(id)}
        aria-current={current ? "page" : undefined}
        onKeyDown={move}
        className="flex min-h-11 min-w-0 flex-1 flex-col justify-center gap-0.5 rounded-md py-2 pr-2 pl-1 outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 aria-[current=page]:bg-accent"
      >
        <span className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium">{summary.title}</span>
          {row.folded && (
            <Badge variant="muted">
              <span aria-hidden="true">{row.descendants}</span>
              <span className="sr-only">{`${row.descendants} sous-agent${row.descendants > 1 ? "s" : ""}`}</span>
            </Badge>
          )}
          {state && <State state={state} />}
        </span>
        <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <time dateTime={summary.updated_at}>{activity(new Date(summary.updated_at), new Date())}</time>
          {depth > 0 && (
            <>
              <span aria-hidden="true">·</span>
              <span>sous-agent</span>
            </>
          )}
        </span>
        <span className="truncate text-xs text-muted-foreground">{row.agent}</span>
      </PlaceLink>
      <ThreadMenu
        prefix={`tl-${id}`}
        id={id}
        title={summary.title}
        archived={summary.archived ?? false}
        open={open}
        send={send}
        onRename={() => setRenaming(true)}
      />
    </li>
  );
}

type MenuProps = {
  prefix: string;
  id: ThreadId;
  title: string;
  archived: boolean;
  open: boolean;
  send: Send;
  onRename: () => void;
};

/**
 * A thread's actions behind a button: rename it, archive it or bring it back (never the main
 * thread). Escape closes it and gives the focus back to its button.
 */
export function ThreadMenu({ prefix, id, title, archived, open, send, onRename }: MenuProps) {
  const [shown, setShown] = useState(false);
  const toggle = `${prefix}-menu`;
  const message = archive(id, !archived);
  const close = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !shown) return;
    event.preventDefault();
    setShown(false);
    focusSoon(toggle);
  };
  return (
    <div className="relative shrink-0" onKeyDown={close}>
      <Button
        id={toggle}
        variant="ghost"
        size="icon"
        aria-label={`Actions : ${title}`}
        aria-expanded={shown}
        aria-controls={`${prefix}-actions`}
        onClick={() => setShown(!shown)}
      >
        <EllipsisVertical />
      </Button>
      {shown && (
        <>
          {/* A tap anywhere else closes the menu. */}
          <div className="fixed inset-0 z-10" aria-hidden="true" onClick={() => setShown(false)} />
          <div
            id={`${prefix}-actions`}
            role="group"
            aria-label={`Actions : ${title}`}
            className="absolute top-full right-0 z-20 mt-1 flex min-w-44 flex-col rounded-md border bg-popover p-1 text-popover-foreground shadow-md"
          >
            <Button
              variant="ghost"
              className="w-full justify-start"
              disabled={!open}
              onClick={() => {
                setShown(false);
                onRename();
              }}
            >
              <Pencil />
              Renommer
            </Button>
            {message && (
              <Button
                variant="ghost"
                className="w-full justify-start"
                disabled={!open}
                onClick={() => {
                  setShown(false);
                  send(message);
                }}
              >
                {archived ? <ArchiveRestore /> : <Archive />}
                {archived ? "Désarchiver" : "Archiver"}
              </Button>
            )}
          </div>
        </>
      )}
    </div>
  );
}

type RenamerProps = {
  fieldId: string;
  id: ThreadId;
  title: string;
  open: boolean;
  send: Send;
  onDone: () => void;
};

/**
 * A thread's title being renamed: Enter saves (if the protocol takes it as a title), Escape
 * cancels. It takes the focus when it shows.
 */
export function Renamer({ fieldId, id, title, open, send, onDone }: RenamerProps) {
  const [text, setText] = useState(title);
  const [error, setError] = useState<string>();
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => box.current?.focus(), []);
  const save = () => {
    if (!open) return;
    if (text.trim() === title.trim()) return onDone();
    const renamed = rename(id, text);
    if ("error" in renamed) setError(renamed.error);
    else if (send(renamed.message)) onDone();
    else setError("Connexion perdue, réessaie.");
  };
  const keys = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Enter") save();
    else if (event.key === "Escape") onDone();
    else return;
    event.preventDefault();
  };
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-1 py-1">
      <div className="flex items-center gap-1">
        <Input
          ref={box}
          id={fieldId}
          value={text}
          aria-label="Nouveau titre"
          onChange={(event) => setText(event.target.value)}
          onKeyDown={keys}
        />
        <Button variant="ghost" size="icon" aria-label="Enregistrer le titre" disabled={!open} onClick={save}>
          <Check />
        </Button>
        <Button variant="ghost" size="icon" aria-label="Annuler" onClick={onDone}>
          <X />
        </Button>
      </div>
      {error && (
        <p role="alert" className="text-xs text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
