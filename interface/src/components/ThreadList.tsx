// The thread list: one row per conversation, the pinned then the newest first, each sub-agent's
// thread under its parent, the snoozed, settled and archived ones folded apart; and each thread's
// menu, to rename, pin, snooze, settle or archive it.

import { Fragment, useEffect, useRef, useState, type ComponentProps, type KeyboardEvent, type ReactNode } from "react";
import { useLanguage } from "../Language";
import { formatAgent } from "../model/choice";
import { dateTime } from "../model/language";
import { menuActions, organize, snooze, snoozePresets, snoozeTime, type MenuChange } from "../model/organize";
import { activity, archive, indicator, rename, wakeTime, type Indicator, type ListRow } from "../model/threads";
import { focusSoon, type Send } from "../page";
import type { ClientMsg, ThreadId, ThreadSummary } from "../protocol/generated";
import {
  Archive,
  ArchiveRestore,
  Check,
  ChevronRight,
  CircleCheck,
  Clock,
  EllipsisVertical,
  FileText,
  Mail,
  Pencil,
  Pin,
  PinOff,
  Play,
  Undo,
  X,
} from "./icons";
import { PlaceLink } from "./PlaceLink";
import { ThreadSearch } from "./ThreadSearch";
import { Badge, Button, buttonClass, cn, Input, Spinner } from "./primitives";

/** The id of thread `id`'s link in the list. */
const linkId = (id: ThreadId) => `tl-${id}`;

type Props = {
  /** All threads the node listed, including those behind a fold. */
  summaries: ThreadSummary[];
  /** The active threads. */
  rows: ListRow[];
  snoozed: ListRow[];
  settled: ListRow[];
  archived: ListRow[];
  /** The thread the page shows, if any. */
  current: ThreadId | undefined;
  /** The selected conversation is covered by the list, not read on screen. */
  coversCurrent?: boolean;
  onFollow?: (() => void) | undefined;
  /** The socket is open, so actions can be sent. */
  open: boolean;
  send: Send;
  onFold: (id: ThreadId, folded: boolean) => void;
};

export function ThreadList({ summaries, rows, snoozed, settled, archived, current, coversCurrent, onFollow, open, send, onFold }: Props) {
  const { t } = useLanguage();
  const shared = { current, coversCurrent, open, send, onFold };
  return (
    <nav aria-label="Conversations" className="thread-list flex min-h-0 flex-1 flex-col gap-2 p-2 pb-[max(0.5rem,env(safe-area-inset-bottom))]"
      onClick={(event) => {
        if (event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey && !event.altKey &&
          event.target instanceof Element && event.target.closest("a[href]")) onFollow?.();
      }}>
      <ThreadSearch summaries={summaries} current={current} create={
        <PlaceLink place={{ view: "new" }} id="thread-new" aria-label={t.newChat} title={t.newChat}
          className={buttonClass({ variant: "ghost", className: "thread-list-new" })}>
          <Pencil />
          <span>{t.newChat}</span>
        </PlaceLink>
      }>
        <Rows rows={rows} {...shared} />
        <Folded title={t.threadList.groups.snoozed} rows={snoozed} {...shared} />
        <Folded title={t.threadList.groups.settled} rows={settled} {...shared} />
        <Folded title={t.threadList.groups.archived} rows={archived} {...shared} />
      </ThreadSearch>
    </nav>
  );
}

type RowsProps = Pick<Props, "rows" | "current" | "coversCurrent" | "open" | "send" | "onFold">;

/** The threads of a section apart, closed until opened; nothing when it has none. */
function Folded({ title, ...props }: RowsProps & { title: string }) {
  if (props.rows.length === 0) return null;
  return (
    <details className="thread-list-fold mt-2">
      <summary className="flex min-h-11 cursor-pointer items-center rounded-md px-3 text-sm font-medium text-muted-foreground hover:bg-accent">
        {title} ({props.rows.length})
      </summary>
      <Rows {...props} />
    </details>
  );
}

function Rows({ rows, current, coversCurrent, open, send, onFold }: RowsProps) {
  return (
    <ul className="@container/threads flex flex-col gap-0.5">
      {rows.map((row) => (
        <ThreadRow
          key={row.summary.id}
          row={row}
          current={current === row.summary.id}
          covered={coversCurrent === true}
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
  covered: boolean;
  open: boolean;
  send: Send;
  onFold: Props["onFold"];
};

/** The state follows the title and wraps below it on deeply nested rows. */
function State({ state }: { state: Indicator }) {
  const { t } = useLanguage();
  const plain = "flex max-w-full shrink-0 items-center gap-1 text-xs wrap-anywhere";
  switch (state) {
    case "waiting":
      return <Badge className="max-w-full rounded-xl wrap-anywhere">{t.childStatus[state]}</Badge>;
    case "running":
      return (
        <span className={`${plain} text-muted-foreground`}>
          <Spinner className="size-3" />
          {t.childStatus[state]}
        </span>
      );
    case "queued":
      return <span className={`${plain} text-muted-foreground`}>{t.childStatus[state]}</span>;
    case "failed":
      return <span className={`${plain} text-destructive`}>{t.childStatus[state]}</span>;
    case "new":
      return (
        <span className={plain}>
          <span className="size-2 rounded-full bg-primary" aria-hidden="true" />
          <span className="sr-only">{t.threadList.unread}</span>
        </span>
      );
  }
}

// A live update can retire the focused row or move it into a folded section.
function returnToSearch(link: HTMLAnchorElement | null) {
  if (!link) return;
  return () => {
    const doc = link.ownerDocument;
    if (doc.activeElement !== link) return;
    const search = link.closest("nav")?.querySelector<HTMLInputElement>('input[type="search"]');
    queueMicrotask(() => {
      if (!link.isConnected && doc.activeElement === doc.body && search?.isConnected) {
        search.focus({ preventScroll: true });
      }
    });
  };
}

function moveBetweenRows(event: KeyboardEvent<HTMLAnchorElement>) {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  if (event.nativeEvent.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const link = event.currentTarget;
  const list = link.closest("nav");
  if (!list) return;
  // Links in closed groups still exist in the DOM but are not keyboard destinations.
  const links = [...list.querySelectorAll<HTMLAnchorElement>(".thread-list-entry")]
    .filter((entry) => !entry.closest("details:not([open])"));
  const index = links.indexOf(link);
  if (index < 0) return;
  event.preventDefault();
  links[index + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
}

/** One thread: title, state, last activity, agent; arrow keys move to the next or previous. */
function ThreadRow({ row, current, covered, open, send, onFold }: RowProps) {
  const { language, t } = useLanguage();
  const labels = t.threadList;
  const [renaming, setRenaming] = useState(false);
  const { summary, depth } = row;
  const { id } = summary;
  const state = indicator(row, current && !covered);
  // Below 15rem the two targets, gaps and padding take 7rem. Keep a visible step
  // between levels without spending another 3.75rem of the remaining text column.
  const indent = { marginInlineStart: `${1.25 * depth}rem`, "--compact-indent": `${2 * Math.min(depth, 3)}%` };
  if (renaming) {
    return (
      <li className="thread-list-row flex items-center gap-1">
        <div className="min-w-0 flex-1 pl-7 @max-[15rem]:ms-(--compact-indent)!" style={indent}>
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
    <li className="thread-list-row flex items-center gap-1">
      <span className="thread-list-leading flex w-11 shrink-0 md:w-6 @max-[15rem]:ms-(--compact-indent)!" style={indent}>
        {row.descendants > 0 ? (
          <Button
            variant="ghost"
            size="small"
            className="w-full px-0 md:h-11"
            aria-label={row.folded ? labels.showChildren : labels.hideChildren}
            aria-expanded={!row.folded}
            disabled={row.holdsCurrent}
            onClick={() => onFold(id, !row.folded)}
          >
            <ChevronRight className={row.folded ? undefined : "rotate-90"} />
          </Button>
        ) : <FileText className="thread-list-glyph" />}
      </span>
      <PlaceLink
        ref={returnToSearch}
        place={{ view: "thread", id }}
        id={linkId(id)}
        aria-current={current ? "page" : undefined}
        onKeyDown={moveBetweenRows}
        className="thread-list-entry flex min-h-11 min-w-0 flex-1 flex-col justify-center gap-0.5 rounded-md p-2 focus-visible:outline-hidden hover:bg-accent focus-visible:ring-2 focus-visible:ring-muted-foreground aria-[current=page]:border-l-2 aria-[current=page]:border-foreground aria-[current=page]:pl-1.5 aria-[current=page]:bg-muted"
      >
        <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5">
          <span className="flex min-w-0 grow basis-16 items-center gap-2">
            {summary.pinned && (
              <span className="flex shrink-0 text-muted-foreground">
                <Pin className="size-3" />
                <span className="sr-only">{labels.pinned}</span>
              </span>
            )}
            <span className="truncate text-sm font-medium">{summary.title}</span>
            {row.folded && (
              <Badge variant="muted">
                <span aria-hidden="true">{row.descendants}</span>
                <span className="sr-only">{labels.children(row.descendants)}</span>
              </Badge>
            )}
          </span>
          {state && <State state={state} />}
        </span>
        <span className="thread-list-meta flex min-w-0 flex-wrap items-center gap-x-3 gap-y-0.5 text-xs text-foreground/70">
          <span className="min-w-0 wrap-anywhere">
            <time dateTime={summary.updated_at}>{activity(new Date(summary.updated_at), new Date())}</time>
            {summary.snoozed_until && Number.isFinite(Date.parse(summary.snoozed_until)) && (
              <>
                {" "}<span aria-hidden="true">·&nbsp;</span>
                <time dateTime={summary.snoozed_until}>
                  {language === "fr"
                    ? wakeTime(new Date(summary.snoozed_until), new Date())
                    : labels.until(dateTime(summary.snoozed_until, language))}
                </time>
              </>
            )}
            {depth > 0 && (
              <>
                {" "}<span aria-hidden="true">·&nbsp;</span>
                <span>{labels.child}</span>
              </>
            )}
          </span>
          <span className="truncate">{formatAgent(row.agent, t.composerDefaultModel)}</span>
        </span>
      </PlaceLink>
      <ThreadMenu
        prefix={`tl-${id}`}
        thread={summary}
        open={open}
        send={send}
        onRename={() => setRenaming(true)}
      />
    </li>
  );
}

type MenuProps = {
  prefix: string;
  thread: ThreadSummary;
  open: boolean;
  send: Send;
  onRename: () => void;
  /** Only the title menu offers an overview. Resolve it when the group opens. */
  overview?: (menuButton: string, dismiss: () => void) => ReactNode;
};

const MENU_ICONS: Record<MenuChange, typeof Pin> = {
  pin: Pin,
  unpin: PinOff,
  unsnooze: Play,
  settle: CircleCheck,
  unsettle: Undo,
  mark_unread: Mail,
};

/**
 * A thread's actions behind a button: rename it, pin, snooze, settle or mark it unread, archive it
 * or bring it back (never the main thread). Escape closes it and gives the focus back to its
 * button.
 */
export function ThreadMenu({ prefix, thread, open, send, onRename, overview }: MenuProps) {
  const { language, t } = useLanguage();
  const labels = t.threadMenu;
  const [shown, setShown] = useState(false);
  const [snoozing, setSnoozing] = useState(false);
  const menu = useRef<HTMLDivElement>(null);
  const { id, title } = thread;
  const archived = thread.archived ?? false;
  const toggle = `${prefix}-menu`;
  const message = archive(id, !archived);
  const hide = () => {
    setShown(false);
    setSnoozing(false);
  };
  // Blur has no destination on a click in the menu's padding or a Tab past the page's
  // last control. Wait for focus to land outside the trigger and its actions.
  useEffect(() => {
    if (!shown) return;
    const leave = (event: FocusEvent) => {
      if (event.target instanceof Node && !menu.current?.contains(event.target)) hide();
    };
    document.addEventListener("focusin", leave);
    return () => document.removeEventListener("focusin", leave);
  }, [shown]);
  const choose = (chosen: ClientMsg) => {
    hide();
    send(chosen);
  };
  const close = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || !shown) return;
    event.preventDefault();
    hide();
    focusSoon(toggle);
  };
  return (
    <div ref={menu} className={cn("shrink-0", !overview && "relative", prefix.startsWith("tl-") && "thread-list-actions")} onKeyDown={close}>
      <Button
        id={toggle}
        variant="ghost"
        size="icon"
        aria-label={labels.actions(title)}
        aria-expanded={shown}
        aria-controls={`${prefix}-actions`}
        onClick={() => (shown ? hide() : setShown(true))}
      >
        <EllipsisVertical />
      </Button>
      {shown && (
        <>
          {/* A tap anywhere else closes the menu. */}
          <div className="fixed inset-0 z-10" aria-hidden="true" onClick={hide} />
          <div
            id={`${prefix}-actions`}
            role="group"
            aria-label={labels.actions(title)}
            className={cn(
              "absolute top-full z-20 mt-1 flex max-h-[60vh] min-w-56 flex-col overflow-y-auto rounded-md border bg-popover p-1 text-popover-foreground shadow-md",
              // Anchor to the trigger, but fit the list even when the date field opens.
              overview
                ? "left-2 w-80 max-w-[calc(100%-1rem)] md:left-4"
                : "right-0 w-max min-w-[min(14rem,100cqi)] max-w-[100cqi] [&_button]:whitespace-normal",
            )}
          >
            {overview?.(toggle, () => {
              hide();
              document.getElementById(toggle)?.focus();
            })}
            <MenuItem
              disabled={!open}
              onClick={() => {
                hide();
                onRename();
              }}
            >
              <Pencil />
              {labels.rename}
            </MenuItem>
            {menuActions(thread, language).map((action) => {
              if (action.type === "snooze") {
                return (
                  <Fragment key="snooze">
                    <MenuItem disabled={!open} aria-expanded={snoozing} onClick={() => setSnoozing(!snoozing)}>
                      <Clock />
                      {action.label}
                    </MenuItem>
                    {snoozing && (
                      <SnoozeTimes
                        fieldId={`${prefix}-until`}
                        open={open}
                        onChoose={(until) => choose(snooze(id, until))}
                      />
                    )}
                  </Fragment>
                );
              }
              const Icon = MENU_ICONS[action.change.type];
              return (
                <MenuItem key={action.change.type} disabled={!open} onClick={() => choose(organize(id, action.change))}>
                  <Icon />
                  {action.label}
                </MenuItem>
              );
            })}
            {message && (
              <MenuItem disabled={!open} onClick={() => choose(message)}>
                {archived ? <ArchiveRestore /> : <Archive />}
                {archived ? labels.unarchive : labels.archive}
              </MenuItem>
            )}
          </div>
        </>
      )}
    </div>
  );
}

function MenuItem(props: ComponentProps<typeof Button>) {
  return <Button variant="ghost" className="w-full shrink-0 justify-start" {...props} />;
}

type SnoozeTimesProps = { fieldId: string; open: boolean; onChoose: (until: Date) => void };

/** The times a thread may be snoozed until: the usual ones, or any other. */
function SnoozeTimes({ fieldId, open, onChoose }: SnoozeTimesProps) {
  const { language, t } = useLanguage();
  const [value, setValue] = useState("");
  const [error, setError] = useState<string>();
  const save = () => {
    const chosen = snoozeTime(value, new Date(), language);
    if ("error" in chosen) setError(chosen.error);
    else onChoose(chosen.until);
  };
  return (
    <div
      role="group"
      aria-label={t.threadMenu.snoozeUntil}
      className="flex shrink-0 flex-col border-y py-1 pl-4 @max-[16rem]/threads:pl-0"
    >
      {snoozePresets(new Date(), language).map((preset) => (
        <MenuItem key={preset.key} disabled={!open} onClick={() => onChoose(preset.until)}>
          {preset.label}
        </MenuItem>
      ))}
      <div className="flex items-center gap-1 pt-1 @max-[16rem]/threads:flex-wrap @max-[16rem]/threads:justify-end">
        <Input
          id={fieldId}
          type="datetime-local"
          className="@max-[16rem]/threads:px-0.5"
          value={value}
          aria-label={t.threadMenu.customDate}
          onChange={(event) => setValue(event.target.value)}
          onKeyDown={(event) => event.key === "Enter" && save()}
        />
        <Button variant="ghost" size="icon" aria-label={t.threadMenu.confirmDate} disabled={!open} onClick={save}>
          <Check />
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

type RenamerProps = {
  fieldId: string;
  id: ThreadId;
  title: string;
  open: boolean;
  send: Send;
  onDone: () => void;
  onCancel?: () => void;
};

/**
 * A thread's title being renamed: Enter saves (if the protocol takes it as a title), Escape
 * cancels. It takes the focus when it shows.
 */
export function Renamer({ fieldId, id, title, open, send, onDone, onCancel = onDone }: RenamerProps) {
  const { t } = useLanguage();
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
    else setError(t.threadMenu.disconnected);
  };
  const keys = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return;
    if (event.key === "Enter") save();
    else if (event.key === "Escape") onCancel();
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
          aria-label={t.threadMenu.newTitle}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={keys}
        />
        <Button variant="ghost" size="icon" aria-label={t.threadMenu.saveTitle} disabled={!open} onClick={save}>
          <Check />
        </Button>
        <Button variant="ghost" size="icon" aria-label={t.cancel} onClick={onCancel}>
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
