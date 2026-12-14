// `/` and `/t/<id>`: a thread's chat; `/new`: a chat whose first message makes a thread. In the
// simple mode the home thread is the one conversation. Another thread is open only to answer its
// cards, and the tool and sub-agent lines do not show.

import { createRef, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Aside } from "../components/Aside";
import { FilesContext } from "../components/FilesContext";
import { FirstTask } from "../components/FirstTask";
import { ChangesTab } from "../components/files/ChangesTab";
import { FilesTab } from "../components/files/FilesTab";
import { PullRequestsTab, type PullSnapshot } from "../components/PullRequestsTab";
import { ArrowLeft, Folder as FolderIcon, Gear, KeyRound, LogOut, Menu, Plus } from "../components/icons";
import { Composer } from "../components/Composer";
import { ModelPicker, ThreadModelPicker } from "../components/ModelPicker";
import { QuoteButton } from "../components/Quotes";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Button, cn, Spinner } from "../components/primitives";
import { Refusal } from "../components/Refusal";
import { RowView, UserBubble } from "../components/Rows";
import { SidePanel } from "../components/SidePanel";
import { Work } from "../components/Steps";
import { Renamer, ThreadMenu } from "../components/ThreadList";
import { ChildTab, ThreadOverview } from "../components/ThreadOverview";
import { UsageMeter } from "../components/UsageMeter";
import { useLanguage } from "../Language";
import type { Chat, Row } from "../model/chat";
import type { ChildPreview } from "../model/childPreview";
import { DraftFiles } from "../model/files";
import { DraftQuotes } from "../model/quote";
import { Folder } from "../model/folder";
import { nameOf } from "../model/paths";
import { agentLabel, chosen, formatAgent, type Choice } from "../model/choice";
import { markRead } from "../model/organize";
import { blocks } from "../model/steps";
import { trayCount, type Elsewhere, type Tray } from "../model/tray";
import type { Overview } from "../model/threads";
import type { Usage } from "../model/usage";
import { focusSoon, type Send } from "../page";
import {
  MAIN_THREAD,
  type Attachment,
  type ProviderChoice,
  type ThreadId,
  type ThreadSummary,
} from "../protocol/generated";
import type { ChatStatus, Delivery, Session } from "../session";
import { discardUpload, upload } from "../upload";

const HOME = { view: "thread", id: MAIN_THREAD } as const;
const fileId = (path: string) => "file:" + encodeURIComponent(path);
const isFileTab = (tab?: string) => tab?.startsWith("file:");
const CHILD = "child";
const EXPIRED = "expired";
const isChildTab = (tab?: string) => tab === CHILD || tab === EXPIRED;
const PULLS = "Pull requests";
// Each tab may retain a 10 MiB document and its editor state.
const MAX_FILE_TABS = 3;

/** What the page keeps of each chat while it shows another; `undefined` is a new thread's. */
export type Kept = {
  drafts: Map<ThreadId | undefined, string>;
  /** The files of each chat's draft. */
  files: Map<ThreadId | undefined, DraftFiles>;
  /** The quotes of each chat's draft. */
  quotes: Map<ThreadId | undefined, DraftQuotes>;
  scrolls: Map<ThreadId, number>;
  /** The side panel's open tab, which stays from one conversation to the next. */
  panel?: string;
  /** The file that each conversation's panel shows. */
  shown: Map<ThreadId, string>;
  fileScope?: { socket?: AbortSignal; fileStream: Session["fileStream"] };
  /** What the new thread being written is to run on. */
  choice?: Choice;
};

type Props = {
  /** The thread shown; `undefined` for a thread not made yet. */
  id: ThreadId | undefined;
  chat: Chat;
  status: ChatStatus;
  socketSignal: AbortSignal | undefined;
  send: Send;
  getOverview: () => Overview | undefined;
  getPreview: (child: ThreadId) => ChildPreview | undefined;
  previewPending: (child: ThreadId, key: symbol) => boolean;
  fileStream: Session["fileStream"];
  acceptsReview: (thread: ThreadId, logId: string) => boolean;
  draftModel: Required<Choice> | undefined;
  pickModel: (model?: Required<Choice>) => void;
  sendMessage: Session["sendMessage"];
  delivery: Delivery | undefined;
  reviewed: Session["reviewed"];
  /** Starts a thread with its first message. */
  create: (text: string, choice: Choice, files: Attachment[], acknowledged?: () => void) => boolean;
  /** The most bytes one attached file may have, once the server said it. */
  fileLimit: number | undefined;
  /** The files of the first message of the thread being made. */
  creatingFiles: Attachment[];
  /** The first message of the thread being made. */
  creatingText: string | undefined;
  /** What a new thread may run on. */
  providers: ProviderChoice[];
  /** The thread as the list has it: its title and menu; read-only if archived. */
  summary: ThreadSummary | undefined;
  /** A list arrived on this stream, not just on a previous connection. */
  listed: boolean;
  kept: Kept;
  /** The list sits beside the chat from `md` up: its link hides there. */
  sidebar: boolean;
  refusal: string | undefined;
  onDismiss: () => void;
  tray: Tray;
  usage: Usage | undefined;
  /** The server asks for no password: no sign-out button. */
  noSignIn: boolean;
  /** `undefined` before the server said: neither mode's controls show yet. */
  simple: boolean | undefined;
};

export function ChatView(props: Props) {
  const { id, chat, status, send, summary, kept, tray, acceptsReview } = props;
  const [renaming, setRenaming] = useState(false);
  const restoreActions = useRef<ThreadId | undefined>(undefined);
  // The title editor replaces the trigger. Restore it on cancellation, not on a later navigation.
  useLayoutEffect(() => {
    const thread = restoreActions.current;
    restoreActions.current = undefined;
    if (thread === undefined || thread !== id || document.activeElement !== document.body) return;
    const button = document.getElementById(`th-${thread}-menu`);
    if (!button || button.closest(":disabled, [hidden], [inert], [aria-hidden=true], [aria-disabled=true]")) return;
    if (button.checkVisibility?.({ visibilityProperty: true, opacityProperty: true }) !== false) button.focus();
  }, [renaming, id]);
  const [excerpt, setExcerpt] = useState<string>();
  const [choice, setChoice] = useState(kept.choice);
  const pressedChoice = useRef<HTMLButtonElement | null>(null);
  const pick = (next: Choice) => {
    kept.choice = next;
    setChoice(next);
  };
  let files = kept.files.get(id);
  if (!files) {
    files = new DraftFiles(upload, discardUpload);
    kept.files.set(id, files);
  }
  let quotes = kept.quotes.get(id);
  if (!quotes) {
    quotes = new DraftQuotes();
    kept.quotes.set(id, quotes);
  }
  useSyncExternalStore(quotes.subscribe, quotes.snapshot);
  const { logId, generation, lastSeq } = chat;
  const reviewReady = useCallback(() => id !== undefined && logId !== undefined &&
    generation === chat.generation && acceptsReview(id, logId), [id, logId, generation, chat, acceptsReview]);
  useLayoutEffect(() => {
    if (logId !== undefined) quotes.keepGeneration(generation);
  }, [quotes, logId, generation]);
  // Check again when sending, in case the socket changed before React redrew the composer.
  const currentView = () => generation === chat.generation && logId === chat.logId && lastSeq === chat.lastSeq;
  const canSendDraft = () => currentView() &&
    (quotes.items.length === 0 || (reviewReady() && quotes.items.every((quote) => quote.generation === generation)));
  const { t, language } = useLanguage();
  const open = status === "open";
  const fresh = id === undefined;
  const archived = summary?.archived ?? false;
  // The list can reveal a pending request or a running turn before its log entry arrives.
  const firstTask = id === MAIN_THREAD && open && props.listed && generation === 0 && lastSeq === 0 &&
    summary?.status === "idle" && summary.open_requests === 0 && !archived &&
    !props.delivery && !props.refusal && trayCount(tray) === 0;
  const pending = fresh ? props.creatingText : undefined;
  const simple = props.simple === true;
  const developer = props.simple === false;
  const provider = developer && !archived && summary?.can_choose_model
    ? props.providers.find((item) => item.id === summary.provider && item.models.length > 0)
    : undefined;
  const destination = chosen(props.providers, choice ?? {});
  const unavailable = fresh
    ? choice !== undefined && (choice.provider !== destination.provider || choice.model !== destination.model)
    : props.draftModel !== undefined && (
        props.draftModel.provider !== provider?.id ||
        !provider.models.some((item) => item.id === props.draftModel?.model)
      );
  const replacement = fresh && unavailable && destination.provider
    ? agentLabel(props.providers, { provider: destination.provider, model: destination.model })
    : undefined;
  const replacementKey = replacement && JSON.stringify([destination, replacement]);
  const footer = useRef<HTMLDivElement>(null);
  // A new offer or a smaller footer can move a focused picker off screen.
  // Leave manual scrolling alone when the catalogue refreshes unchanged.
  useLayoutEffect(() => {
    const area = footer.current;
    if (!replacementKey || !area) return;
    const reveal = () => {
      if (area.scrollHeight <= area.clientHeight) return;
      area.querySelector(".composer-actions:has(select:focus)")?.scrollIntoView({
        block: "nearest", inline: "nearest",
      });
    };
    if (typeof ResizeObserver === "undefined") return reveal();
    const observer = new ResizeObserver(reveal);
    observer.observe(area);
    return () => observer.disconnect();
  }, [replacementKey]);
  const controls = fresh && props.providers.length > 0 ? (
    <ModelPicker providers={props.providers} choice={choice ?? {}} disabled={false} onChange={pick} />
  ) : provider ? (
    <ThreadModelPicker
      provider={provider}
      current={summary?.model}
      draft={unavailable ? undefined : props.draftModel?.model}
      onChange={(model) => props.pickModel(model ? { provider: provider.id, model } : undefined)}
    />
  ) : null;
  // A thread the simple mode opens for its cards only.
  const aside = simple && id !== MAIN_THREAD;
  const technical = ["tool", "thought", "child_ended"];
  const rows = simple ? chat.rows.filter(({ item }) => !technical.includes(item.kind)) : chat.rows;
  const running = chat.running ? chat.turns.length - 1 : undefined;
  const draw = ({ item }: Row) => <RowView item={item} open={open} send={send} simple={simple} />;
  // The simple mode shows no tool line: one line says that the turn runs, unless it just asked
  // something. A card left open by an earlier turn does not hide it.
  const last = chat.rows.at(-1)?.item;
  const asked = last?.kind === "request" && last.outcome === null;
  const working = simple && open && chat.running && !asked;
  // Session replacements can reuse the same thread, user and stream numbers. Never
  // carry a listing, document or remembered path onto a different socket.
  const { fileStream } = props;
  const socket = props.socketSignal?.aborted ? undefined : props.socketSignal;
  const stream = id !== undefined ? fileStream(id) : undefined;
  const currentFileStream = useCallback(() => !!socket && !socket.aborted && stream !== undefined &&
    id !== undefined && fileStream(id) === stream, [fileStream, id, stream, socket]);
  const folder = useMemo(() => id === undefined ? undefined : new Folder(id, currentFileStream), [id, currentFileStream]);
  const [previous, setPrevious] = useState(stream);
  const [scope, setScope] = useState(kept.fileScope);
  const [panel, setPanel] = useState(kept.panel);
  useLayoutEffect(() => {
    if (kept.fileScope !== scope) {
      kept.fileScope = scope;
      kept.shown.clear();
    }
    if (!panel) kept.panel = undefined;
  }, [kept, scope, panel]);
  // The selected tab survives navigation, but a new conversation has no folder yet.
  const panelVisible = panel !== undefined && folder !== undefined;
  const [file, setFile] = useState(() => (id === undefined ? undefined : kept.shown.get(id)));
  const [extra, setExtra] = useState<{ stream: number; paths: string[] }>();
  const [picked, setPicked] = useState<{ id: ThreadId; key: symbol; menuButton: string; from?: string }>();
  const candidate = picked && props.getPreview(picked.id);
  const preview = candidate && candidate.key === picked?.key ? candidate : undefined;
  const previewWaiting = picked && !preview && props.previewPending(picked.id, picked.key);
  const childLabel = preview ? `${t.preview} #${preview.child.id}` : previewWaiting || panel === EXPIRED ? t.preview : undefined;
  // A reading belongs to just one open panel, socket and hello.
  const pulls = useMemo(() => createRef<PullSnapshot>(), [panelVisible, currentFileStream]);
  const paths = extra?.paths ?? [];
  const full = paths.length >= MAX_FILE_TABS;
  const lastPath = paths.at(-1);
  const neighbour = lastPath !== undefined && extra?.stream === stream ? fileId(lastPath) : undefined;
  // Expiry must not implicitly start a suspended file request. With pinned files keep
  // only an empty slot until the reader chooses a tab. No tab outlives its stream.
  if (picked && !preview && !previewWaiting) {
    setPicked(undefined);
    if (panel === CHILD) setPanel(neighbour ? EXPIRED : undefined);
  }
  // Only a reconnect of this Session may keep the selected Changes turn.
  const replaced = scope?.fileStream !== fileStream;
  const reset = replaced || scope?.socket !== socket || (previous !== undefined && previous !== stream);
  if (previous !== stream) setPrevious(stream);
  if (reset) {
    setScope({ socket, fileStream });
    setFile(undefined);
    if (panel === "files" || (panel === "changes" && replaced)) setPanel(undefined);
  }
  // Do not let a vanished developer tab implicitly fall back to a folder read.
  if (!developer && (panel === "changes" || panel === "pulls")) setPanel(undefined);
  if (extra && (reset || extra.stream !== stream)) {
    setExtra(undefined);
    if (isFileTab(panel) || isChildTab(panel)) setPanel(undefined);
  }
  const openPanel = (tab: string | undefined) => {
    kept.panel = isFileTab(tab) || isChildTab(tab) ? undefined : tab;
    if (tab === undefined) {
      setExtra(undefined);
      setPicked(undefined);
    }
    setPanel(tab);
  };
  const closeChild = () => {
    if (!currentFileStream()) return openPanel(undefined);
    // The list can retire this child before the scheduled redraw. Let expiry
    // remove it without reopening a suspended viewer and starting a request.
    if (picked && props.getPreview(picked.id)?.key !== picked.key && !props.previewPending(picked.id, picked.key)) return;
    setPicked(undefined);
    if (isChildTab(panel)) openPanel(picked?.from ?? neighbour);
  };
  const openTab = !developer || stream === undefined || !open ? undefined : (path: string) => {
    if (!currentFileStream()) return;
    if (!paths.includes(path)) {
      if (full) return;
      setExtra({ stream, paths: [...paths, path] });
    }
    openPanel(fileId(path));
  };
  const closeTab = (path: string) => {
    if (!extra || !currentFileStream()) return;
    const remaining = paths.filter(other => other !== path);
    if (picked?.from === fileId(path)) setPicked({ ...picked, from: undefined });
    setExtra({ stream: extra.stream, paths: remaining });
    if (panel !== fileId(path)) return;
    const next = remaining[paths.indexOf(path)] ?? remaining.at(-1);
    openPanel(next === undefined ? "files" : fileId(next));
  };
  const showFile = (path: string | undefined) => {
    if (id === undefined || !currentFileStream()) return;
    if (path === undefined) kept.shown.delete(id);
    else kept.shown.set(id, path);
    setFile(path);
  };
  const shownFiles = useMemo(
    () =>
      folder && stream !== undefined ? {
        folder,
        open: (path: string) => {
          if (!currentFileStream()) return;
          kept.panel = "files";
          kept.shown.set(folder.thread, path);
          setPanel("files");
          setFile(path);
        },
      } : undefined,
    [folder, kept, stream, currentFileStream],
  );
  // A turn that ends may have written files that its messages name.
  const settled = useRef(chat.rows.length);
  useEffect(() => {
    if (chat.running || settled.current === chat.rows.length) return;
    settled.current = chat.rows.length;
    folder?.forget();
  }, [chat.running, chat.rows.length, folder]);
  // The pending receipt briefly replaces the editor. Restore keyboard focus only if the
  // owner stayed here and has not moved to another control.
  const sending = useRef(false);
  const waiting = props.delivery === "pending";
  const progress = props.delivery === "recorded" ? t.messageRecorded
    : status === "connecting" || status === "replaying" ? t[status] : undefined;
  useLayoutEffect(() => {
    if (sending.current && !waiting && document.activeElement === document.body) {
      document.getElementById("message")?.focus({ preventScroll: true });
    }
    sending.current = waiting;
  }, [waiting]);
  const view = useRef<HTMLDivElement>(null);
  // Showing a thread takes its unread mark back; a mark set while it shows stays.
  const looked = useRef(false);
  useEffect(() => {
    if (looked.current || !summary) return;
    const message = markRead(summary);
    looked.current = !message || send(message);
  }, [summary, send]);
  // A thread opens where it was left.
  useLayoutEffect(() => {
    const top = id === undefined ? 0 : (kept.scrolls.get(id) ?? 0);
    if (view.current && top !== 0) view.current.scrollTop = top;
  }, [id, kept]);
  // Resizing the reversed chat can clip a focused request control or the open file guide.
  useLayoutEffect(() => {
    const viewport = view.current;
    if (!viewport || typeof ResizeObserver === "undefined") return;
    const mobile = matchMedia("(width < 48rem)");
    const observer = new ResizeObserver(() => {
      const focused = document.activeElement;
      if (
        mobile.matches && viewport.contains(focused) &&
        focused?.matches(
          'li[id^="request-"][tabindex="-1"] :is(button, input, textarea), ' +
          '[aria-labelledby="first-task"] > details[open] > summary',
        )
      ) {
        focused.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    });
    observer.observe(viewport);
    return () => observer.disconnect();
  }, []);

  return (
    <FilesContext value={shownFiles}>
      <div className={cn(
        "chat-page flex h-dvh min-w-0 flex-1 flex-col",
        fresh && "chat-new",
        tray.here.length > 0 && "chat-review",
      )}>
        <header className="chat-header relative shrink-0 bg-background pt-[env(safe-area-inset-top)]">
          <div className={cn(
            "chat-toolbar mx-auto flex min-h-12 max-w-3xl flex-wrap items-center gap-x-1 border-b border-border/70 px-2 md:flex-nowrap md:px-4",
            developer && !fresh && "relative",
          )}>
            {developer && (
              <PlaceLink
                place={{ view: "list" }}
                aria-label="Conversations"
                className={cn(ICON_LINK, props.sidebar ? "md:hidden" : "chat-nav")}
              >
                <Menu />
              </PlaceLink>
            )}
            {aside && (
              <PlaceLink place={HOME} aria-label={t.back} className={cn(ICON_LINK, "chat-nav")}>
                <ArrowLeft />
              </PlaceLink>
            )}
            {simple ? (
              <h1 className="min-w-0 truncate font-semibold">{(aside && summary?.title) || "Fronde"}</h1>
            ) : fresh ? (
              <h1 className="min-w-0 truncate font-semibold">{t.newChat}</h1>
            ) : !developer || !summary ? (
              <span className="font-semibold">Fronde</span>
            ) : renaming ? (
              <Renamer
                fieldId={`th-${summary.id}-title`}
                id={summary.id}
                title={summary.title}
                open={open}
                send={send}
                onDone={() => setRenaming(false)}
                onCancel={() => {
                  restoreActions.current = summary.id;
                  setRenaming(false);
                }}
              />
            ) : (
              <>
                <div className="chat-title min-w-0 max-md:max-w-[calc(100%-6rem)] md:text-sm">
                  <h1 className="truncate font-semibold">{summary.title}</h1>
                  {!provider && (
                    <p className="truncate text-xs text-muted-foreground">
                      {formatAgent(agentLabel(props.providers, summary), t.composerDefaultModel)}
                    </p>
                  )}
                </div>
                <ThreadMenu
                  prefix={`th-${summary.id}`}
                  thread={summary}
                  open={open}
                  send={send}
                  onRename={() => setRenaming(true)}
                  overview={(menuButton, dismiss) => {
                    const overview = open && props.getOverview();
                    if (!overview) return null;
                    const changes = !props.noSignIn && logId && reviewReady() ? () => {
                      if (!reviewReady() || props.getOverview()?.stream !== overview.stream) return;
                      dismiss();
                      openPanel("changes");
                    } : undefined;
                    if (!changes && overview.children.length === 0) return null;
                    return (
                      <ThreadOverview
                        key={overview.stream}
                        menuButton={menuButton}
                        stream={overview.stream}
                        getOverview={props.getOverview}
                        getPreview={props.getPreview}
                        onPreview={({ child, key }) => {
                          dismiss();
                          setPicked({
                            id: child.id, key, menuButton,
                            from: isChildTab(panel) ? picked?.from : panel,
                          });
                          openPanel(CHILD);
                        }}
                        onChanges={changes}
                      />
                    );
                  }}
                />
              </>
            )}
            <div className="chat-tools contents text-foreground/70 md:ml-auto md:flex md:flex-wrap md:items-center md:justify-end md:gap-1">
              {(developer || (simple && !aside)) && (
                <>
                  {folder && (
                    <button
                      type="button"
                      aria-label={t.files}
                      aria-disabled={stream === undefined}
                      aria-pressed={panel === "files"}
                      className={cn(ICON_LINK, "aria-disabled:cursor-default aria-disabled:opacity-50 aria-pressed:bg-secondary aria-pressed:text-foreground")}
                      onClick={(event) => {
                        event.currentTarget.focus();
                        if (!currentFileStream()) return;
                        folder.forget();
                        openPanel(panel === "files" ? undefined : "files");
                      }}
                    >
                      <FolderIcon />
                    </button>
                  )}
                  <PlaceLink place={{ view: "connections" }} aria-label={t.connections} className={ICON_LINK}>
                    <KeyRound />
                  </PlaceLink>
                  <PlaceLink place={{ view: "settings" }} aria-label={t.settings} className={ICON_LINK}>
                    <Gear />
                  </PlaceLink>
                </>
              )}
              {developer && props.usage && <UsageMeter usage={props.usage} />}
              {developer && !fresh && (
                <PlaceLink place={{ view: "new" }} aria-label={t.newChat} className={ICON_LINK}>
                  <Plus />
                </PlaceLink>
              )}
              {!props.noSignIn && (
                <form method="post" action="/auth/sign-out">
                  <Button variant="ghost" size="small" type="submit" aria-label={t.signOut} className="max-sm:min-w-11">
                    <LogOut />
                    <span className="max-sm:hidden">{t.signOut}</span>
                  </Button>
                </form>
              )}
            </div>
          </div>
        </header>
        {props.refusal && <Refusal reason={props.refusal} onDismiss={props.onDismiss} />}
        {/* Reversed, so the view starts at the end and stays there as the chat grows. */}
        <div
          ref={view}
          // The quote button keeps within it.
          data-quote-view
          className="flex min-h-0 flex-1 flex-col-reverse overflow-y-auto"
          onScroll={(event) => {
            if (id !== undefined) kept.scrolls.set(id, event.currentTarget.scrollTop);
          }}
        >
          <ol aria-label="Conversation" className="mx-auto flex w-full max-w-3xl flex-col gap-3 px-4 py-4">
            {blocks(rows, chat.turns, running).map((block) =>
              block.type === "work" ? (
                <li key={block.key} className="min-w-0">
                  <Work block={block} render={draw} />
                </li>
              ) : (
                // The id is where the tray scrolls to.
                <li
                  key={block.row.key}
                  id={block.row.item.kind === "request" ? `request-${block.row.item.id}` : undefined}
                  tabIndex={block.row.item.kind === "request" && block.row.item.outcome === null ? -1 : undefined}
                  // A quote of this row keeps its event number.
                  data-seq={block.row.seq}
                  className="group/request relative scroll-mt-4 focus:outline-none"
                >
                  {draw(block.row)}
                </li>
              ),
            )}
            {working && (
              <li key="working">
                <p role="status" className="flex items-center gap-2 px-1 text-sm text-muted-foreground">
                  <Spinner />
                  {t.working}
                </p>
              </li>
            )}
            {pending !== undefined && (
              <li key="pending" className="flex flex-col gap-1">
                <UserBubble text={pending} by={undefined} attachments={props.creatingFiles} />
                <p role="status" className="flex items-center justify-end gap-2 text-xs text-muted-foreground">
                  <Spinner className="size-3" />
                  Création de la conversation…
                </p>
              </li>
            )}
          </ol>
          {firstTask && <FirstTask key={language} />}
        </div>
        <div ref={footer} className="chat-footer shrink-0 border-t px-4 pt-3 pb-[max(0.75rem,env(safe-area-inset-bottom))]">
          {trayCount(tray) > 0 && <RequestTray tray={tray} />}
          {aside ? (
            <p className="mx-auto max-w-3xl py-2 text-center text-sm text-muted-foreground">
              Pour écrire,{" "}
              <PlaceLink place={HOME} className="rounded-sm underline underline-offset-2 outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50">
                reviens à la conversation
              </PlaceLink>
              .
            </p>
          ) : props.simple === undefined && id !== MAIN_THREAD ? (
            <p role="status" className="mx-auto max-w-3xl py-2 text-center text-sm text-muted-foreground">
              {t.connecting}
            </p>
          ) : archived ? (
            <p role="status" className="mx-auto max-w-3xl py-2 text-center text-sm text-muted-foreground">
              Conversation archivée : désarchive-la pour lui écrire.
            </p>
          ) : developer && !fresh && excerpt !== undefined ? (
            <Aside
              excerpt={excerpt}
              providers={props.providers}
              open={open}
              creating={props.creatingText !== undefined}
              onCreate={(text, destination) => props.create(text, destination, [])}
              onStop={chat.running ? () => send({ type: "cancel", thread: id }) : undefined}
              onCancel={() => {
                setExcerpt(undefined);
                focusSoon("message");
              }}
            />
          ) : waiting ? (
            <p role="status" className="mx-auto flex max-w-3xl items-center gap-2 py-2 text-sm text-muted-foreground">
              <Spinner className="size-3" />
              {t.sendingMessage}
            </p>
          ) : pending === undefined && (
            <>
              <QuoteButton
                key={generation}
                onQuote={(passage) => {
                  if (generation === chat.generation) quotes.add(passage, generation);
                }}
                onAside={
                  developer && !fresh && props.providers.length > 0 && props.creatingText === undefined
                    ? setExcerpt
                    : undefined
                }
              />
              {unavailable && (
                <p role="alert" className={cn("mx-auto mb-1 max-w-3xl", replacement ? "text-xs/3.5" : "text-sm")}>
                  {t.choiceUnavailable}{" "}
                  {replacement && (
                    <strong id="replacement-choice" className="wrap-anywhere">
                      {replacement.provider.trim() || destination.provider} ·{" "}
                      {replacement.model?.trim() || destination.model || t.composerDefaultModel}
                    </strong>
                  )}{" "}
                  {/* A touch can deliver its click to a different button after the catalogue changes.
                      Keep the gesture on the same named offer; keyboard and assistive clicks have no press. */}
                  <Button
                    key={replacementKey}
                    size="small"
                    variant="outline"
                    aria-describedby={replacement && "replacement-choice"}
                    onPointerDown={(event) => { pressedChoice.current = event.currentTarget; }}
                    onPointerCancel={() => { pressedChoice.current = null; }}
                    onClick={(event) => {
                      const pressedHere = pressedChoice.current === event.currentTarget;
                      pressedChoice.current = null;
                      if (!fresh) props.pickModel();
                      else if (event.detail === 0 || pressedHere) pick(destination);
                    }}
                  >
                    {!fresh ? t.keepCurrentModel : replacement ? t.confirmChoice : t.resetChoice}
                  </Button>
                </p>
              )}
              {progress && (
                <p role="status" className="mx-auto mb-1 max-w-3xl text-sm text-muted-foreground">
                  {progress}
                </p>
              )}
              {props.delivery === "unconfirmed" && id !== undefined && (
                <div className="mx-auto mb-2 flex max-w-3xl flex-wrap items-center gap-2 text-sm">
                  <p role="alert" className="flex-1">{t.sendUnconfirmed}</p>
                  <Button size="small" variant="outline" disabled={!open} onClick={() => {
                    if (currentView()) props.reviewed(id);
                  }}>
                    {t.checkedConversation}
                  </Button>
                </div>
              )}
              <Composer
                controls={controls}
                blocked={unavailable || props.delivery === "unconfirmed"}
                quotes={quotes}
                running={chat.running}
                status={status === "open" && !canSendDraft() ? "reconnecting" : status}
                socketSignal={panelVisible ? undefined : props.socketSignal}
                placeholder={fresh ? t.firstMessage : t.messageFronde}
                draft={kept.drafts.get(id) ?? ""}
                onDraft={(text) => kept.drafts.set(id, text)}
                files={files}
                canAttach={props.simple !== undefined}
                fileLimit={props.fileLimit}
                onSubmit={(text, attached) => {
                  if (!canSendDraft()) return;
                  const recorded = () => {
                    kept.drafts.delete(id);
                    files.clear();
                    quotes.clear();
                    if (fresh) kept.choice = undefined;
                    else props.pickModel();
                  };
                  if (fresh) {
                    const sent = props.create(text, destination, attached, recorded);
                    // A retry is still the same draft, even when its original choice was implicit.
                    if (sent) pick(destination);
                    return;
                  }
                  props.sendMessage(id, props.draftModel, text, attached, recorded);
                }}
                onStop={() => send({ type: "cancel", thread: id })}
              />
            </>
          )}
        </div>
      </div>
      {panelVisible && (
        <SidePanel
          focusFrom={panel === CHILD ? picked : undefined}
          tabs={[
            {
              id: "files",
              label: t.files,
              retain: developer && (panel === "files" || isFileTab(panel) || isChildTab(panel)),
              content: stream === undefined ? <p role="status" className="p-3 text-sm">{t.reviewPending}</p> : (
                <FilesTab
                  folder={folder}
                  file={file}
                  ready={currentFileStream}
                  onOpen={showFile}
                  onTab={openTab}
                  limitedTo={full ? paths : undefined}
                />
              ),
            },
            ...paths.map((path) => {
              const close = () => closeTab(path);
              const name = nameOf(path);
              const duplicate = paths.some(other => other !== path && nameOf(other) === name);
              const label = [t.files, t.changes, PULLS, childLabel].includes(name) ? "./" + path : duplicate ? path : name;
              return {
                id: fileId(path),
                label,
                title: path,
                retain: true,
                onClose: close,
                content: <FilesTab folder={folder} file={path} onClose={close} ready={currentFileStream} />,
              };
            }),
            ...(childLabel ? [{
              id: picked ? CHILD : EXPIRED,
              label: childLabel,
              title: preview?.child.title,
              retain: true,
              onClose: closeChild,
              content: <ChildTab key={preview?.child.id} preview={preview} waiting={previewWaiting} onClose={closeChild}
                current={() => !!preview && props.getPreview(preview.child.id)?.key === preview.key} />,
            }] : []),
            // Keep the selected tab during a switch. Falling back to Files would load the folder.
            ...(developer && (logId || panel === "changes") ? [{
              id: "changes",
              label: t.changes,
              content: open && logId && reviewReady() ? (
                <ChangesTab
                  key={generation}
                  thread={folder.thread}
                  logId={logId}
                  ready={reviewReady}
                  rows={chat.rows}
                  completed={chat.turns.length - (chat.running ? 1 : 0)}
                  onComment={archived ? undefined : (quote) => {
                    if (!reviewReady()) return;
                    quotes.add(quote, generation);
                    openPanel(undefined);
                  }}
                />
              ) : (
                <ChangesTab key={generation} waiting={open && !logId ? t.reviewUnavailable : t.reviewPending} />
              ),
            }] : []),
            ...(developer ? [{
              id: "pulls",
              label: PULLS,
              content: stream === undefined ? <p role="status" className="p-3 text-sm">{t.reviewPending}</p> : (
                <PullRequestsTab key={stream} thread={folder.thread} ready={currentFileStream} saved={pulls} />
              ),
            }] : []),
          ]}
          active={panel}
          onSelect={(tab) => {
            if (tab === CHILD && picked && panel !== CHILD) setPicked({ ...picked, from: panel });
            openPanel(tab);
          }}
          onClose={() => openPanel(undefined)}
        />
      )}
    </FilesContext>
  );
}

/**
 * Above the message box: each open card of this thread by its title (a tap scrolls to it), then
 * the other threads that wait for an answer.
 */
function RequestTray({ tray }: { tray: Tray }) {
  const { t } = useLanguage();
  // Stop both the browser and PlaceLink before they follow a stale destination.
  function guard(thread: Elsewhere) {
    const check = (event: React.MouseEvent<HTMLAnchorElement>) => {
      if (tray.stillWaiting(thread)) return;
      event.preventDefault();
      event.stopPropagation();
    };
    return { onClickCapture: check, onAuxClickCapture: check };
  }
  return (
    <nav aria-label={t.pendingRequests} className="mx-auto mb-2 flex max-h-[25dvh] max-w-3xl flex-col gap-1 overflow-y-auto p-1">
      <p role="status" className="text-xs font-medium text-muted-foreground">
        {t.pendingCount(trayCount(tray))}
      </p>
      {tray.here.length > 0 && (
        <ul className="flex flex-wrap gap-1">
          {tray.here.map((card, index) => (
            <li key={card.id} className="max-w-full min-w-0">
              <Button
                variant="outline"
                size="small"
                className="max-w-full"
                aria-controls={`request-${card.id}`}
                onClick={() => {
                  if (!tray.stillWaiting(card)) return;
                  const target = document.getElementById(`request-${card.id}`);
                  target?.focus({ preventScroll: true });
                  target?.scrollIntoView();
                }}
              >
                {tray.here.length > 1 && <span className="text-muted-foreground tabular-nums">{index + 1}.</span>}{" "}
                <span className="min-w-0 truncate">{card.title || t.request}</span>
              </Button>
            </li>
          ))}
        </ul>
      )}
      {tray.elsewhere.length > 0 && (
        <p className="pending-elsewhere flex min-w-0 flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
          <span className="shrink-0">{t.elsewhere}</span>
          {tray.elsewhere.map((thread) => (
            <PlaceLink
              key={thread.thread}
              {...guard(thread)}
              place={{ view: "thread", id: thread.thread }}
              className="inline-flex min-h-11 max-w-full items-center rounded-sm underline underline-offset-2 outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-8"
            >
              <span className="truncate">{thread.title}</span>{" "}
              <span className="ms-1 shrink-0 tabular-nums">({thread.count})</span>
            </PlaceLink>
          ))}
        </p>
      )}
    </nav>
  );
}
