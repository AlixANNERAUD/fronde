// The pages of the signed-in user: `/`, `/t/<id>`, `/threads` (the thread list, the whole screen
// on a phone) and `/new`. From `md` up the list sits beside the chat from the first thread.
// The simple mode has one conversation: `/threads` and `/new` lead to it.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, Gear, KeyRound, LogOut, Menu, Plus } from "../components/icons";
import { MachineFrame, PeerFrame } from "../components/PeerFrame";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Button } from "../components/primitives";
import { Refusal } from "../components/Refusal";
import { ThreadInbox } from "../components/ThreadInbox";
import { ThreadList } from "../components/ThreadList";
import { UsageMeter } from "../components/UsageMeter";
import { useLanguage } from "../Language";
import { Chat } from "../model/chat";
import type { Choice } from "../model/choice";
import { localPage, openedMachine } from "../model/machines";
import { tabTitle, trayCount } from "../model/tray";
import { MAIN_THREAD, type ThreadId } from "../protocol/generated";
import { navigate, type Place } from "../router";
import { Session, socketUrl } from "../session";
import { ChatView, type Kept } from "./ChatView";
import { NewConversation } from "./NewConversation";
import { Settings } from "./Settings";
import { SettingsFrame } from "./SettingsFrame";
import { UsagePage } from "./Usage";
import { useNodeSettings } from "./useNodeSettings";

// The rail and the phone use the same controls. Move each portal's host into
// the visible slot to keep local state and the toolbar's keyboard order.
function useWorkspaceSlot(className: string) {
  const [host] = useState(() => {
    const element = document.createElement("div");
    element.className = className;
    return element;
  });
  const mount = useCallback((slot: HTMLDivElement) => {
    slot.append(host);
    return () => host.remove();
  }, [host]);
  return { host, slot: <div className="contents" ref={mount} /> };
}

const COMPACT = "(width < 48rem)";
const compact = () => matchMedia(COMPACT).matches;

// Moving a host can drop focus. Only follow the control that had it just
// before the breakpoint changed, never the editor or another panel.
function useWorkspaceLayout() {
  const controls = useWorkspaceSlot("workspace-actions contents");
  const { host } = controls;
  const focused = useRef<HTMLElement | null>(null);
  const resume = useRef<{ link: HTMLElement; field: HTMLElement } | null>(null);
  const subscribe = useCallback((update: () => void) => {
    const media = matchMedia(COMPACT);
    const change = () => {
      const current = document.activeElement;
      focused.current = current instanceof HTMLElement && (
        current.closest(".workspace-sidebar") || host.contains(current) || current.matches('.chat-nav[href="/threads"]')
      ) ? current : null;
      update();
    };
    media.addEventListener("change", change);
    return () => media.removeEventListener("change", change);
  }, [host]);
  const narrow = useSyncExternalStore(subscribe, compact);
  useLayoutEffect(() => {
    const previous = focused.current;
    const parked = resume.current;
    focused.current = resume.current = null;
    if (!previous || (document.activeElement !== document.body && document.activeElement !== previous)) return;
    let target: HTMLElement | null = null;
    if (previous.matches('a[href="/new"]')) {
      target = document.querySelector<HTMLElement>('#thread-new, .workspace-actions > a[href="/new"]');
    } else if (host.contains(previous)) {
      target = previous;
    } else if (parked?.link === previous) {
      target = parked.field;
    }
    if (target?.isConnected && !target.closest(":disabled, [hidden], [inert], [aria-hidden=true], [aria-disabled=true]") &&
      target.checkVisibility?.({ visibilityProperty: true, opacityProperty: true }) !== false) {
      target.focus();
      return;
    }
    // A rail-only field yields to Conversations. A return belongs to that
    // exact link, not to another conversation or a newly mounted toolbar.
    const link = document.querySelector<HTMLElement>('.workspace-sidebar > a, .chat-nav[href="/threads"]');
    if (narrow && link) resume.current = { link, field: previous };
    link?.focus();
  }, [host, narrow]);
  return { narrow, controls };
}

/** The signed-in pages share one session, which moving between them keeps. */
export function SignedIn({ place }: { place: Place }) {
  const [session] = useState(
    () =>
      new Session({
        // The thread the address names is streamed from the first hello.
        thread: place.view === "thread" ? place.id : MAIN_THREAD,
        url: socketUrl(location),
        onCreated: (id) => navigate({ view: "thread", id }),
        onSignedOut: () => location.assign("/sign-in"),
      }),
  );
  useEffect(() => session.start(), [session]);
  return (
    <PeerFrame>
      <Workspace place={place} session={session} />
    </PeerFrame>
  );
}

export function Workspace({ place, session }: { place: Place; session: Session }) {
  useSyncExternalStore(session.subscribe, session.snapshot);
  const { narrow, controls } = useWorkspaceLayout();
  const conversations = useWorkspaceSlot("contents");
  // A phone need not render every row before the first visit to the list.
  const showList = !narrow || place.view === "list";
  const [keepList, setKeepList] = useState(showList);
  if (!keepList && showList) setKeepList(true);
  const [kept] = useState<Kept>(() => ({
    drafts: new Map(),
    files: new Map(),
    quotes: new Map(),
    scrolls: new Map(),
    shown: new Map(),
  }));
  const [models, setModels] = useState(() => new Map<ThreadId, Required<Choice>>());
  const [showHere, setShowHere] = useState(false);
  const [attempt, setAttempt] = useState<AbortSignal>();
  useEffect(() => {
    if (place.view !== "new") setAttempt(undefined);
  }, [place.view]);
  const { threads, status, send } = session;
  const section = place.view === "connections" || place.view === "settings" || place.view === "administration"
    ? place.view
    : undefined;
  const nodeSettings = useNodeSettings(section);
  const developmentPage = place.view === "list" || place.view === "new";
  // Neither a simple peer nor a local restart in simple mode can substitute another thread.
  const unavailable = threads.simple === true && place.view === "new" && (place.fromMachine || !!attempt);
  const cancelled = place.view === "new" && attempt && (attempt.aborted || session.machineSignal !== attempt ||
    place.fromMachine || openedMachine(document.cookie));
  const redirected = threads.simple === true && developmentPage && !unavailable;
  useEffect(() => {
    if (redirected) navigate({ view: "thread", id: MAIN_THREAD }, true);
  }, [redirected]);
  const id = place.view === "thread" ? place.id : undefined;
  useEffect(() => {
    if (id !== undefined) session.show(id);
  }, [session, id]);

  const rows = threads.rows();
  const snoozed = threads.rows("snoozed");
  const settled = threads.rows("settled");
  const archived = threads.rows("archived");
  // Seeing a reply belongs to the displayed conversation, not to the presence
  // of a sidebar. A replacement hello can arrive before the next redraw.
  const stream = id === undefined ? undefined : threads.listedStream(id);
  useEffect(() => {
    if (threads.simple !== false || id === undefined || stream === undefined) return;
    const row = [rows, snoozed, settled, archived].flat().find(({ summary }) => summary.id === id);
    if (!row) return;
    const look = () => {
      if (document.visibilityState === "visible" && threads.listedStream(id) === stream &&
        threads.summary(id) === row.summary) row.see();
    };
    look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  });
  // The shown thread's open cards from its chat, the others' from the list.
  const tray = session.tray(id);
  const inbox = place.view === "list" ? threads.inboxStream() : undefined;
  const title = tabTitle(place.view === "list" && inbox === undefined ? 0 : trayCount(tray));
  // « (N) Fronde » while cards wait for an answer, in any thread.
  useEffect(() => {
    document.title = title;
  }, [title]);

  const list = (
    <ThreadList
      summaries={threads.list}
      rows={rows}
      snoozed={snoozed}
      settled={settled}
      archived={archived}
      current={id}
      open={status === "open" && showList}
      send={send}
      onFold={session.setFolded}
    />
  );
  const { t } = useLanguage();
  const refused = threads.refusal;
  const refusal = refused?.clientId && refused.thread !== undefined && refused.thread !== id ? undefined : refused?.reason;

  if (redirected) return null;
  if (unavailable || cancelled) {
    return (
      <main className="mx-auto max-w-lg p-6 text-sm">
        <p role="alert">{unavailable ? t.singleConversationOnly : t.machineUnavailable}</p>
        <PlaceLink place={{ view: "thread", id: unavailable ? MAIN_THREAD : threads.current }}
          className="inline-flex min-h-11 items-center underline">
          {unavailable ? t.openExisting : t.back}
        </PlaceLink>
      </main>
    );
  }
  if (threads.simple === undefined && developmentPage) {
    return <p role="status" className="p-4 text-sm text-muted-foreground">{t.connecting}</p>;
  }

  const developer = threads.simple === false;
  const sidebar = developer && !narrow;
  // Limits share the settings navigation, but only use data from the socket.
  if (section || place.view === "usage") {
    return (
      <SettingsFrame thread={threads.current} section={section ?? "usage"} sidebar={sidebar}>
        {section
          ? <Settings section={section} simple={threads.simple} node={nodeSettings} />
          : <UsagePage status={status} usage={threads.usage} />}
      </SettingsFrame>
    );
  }

  // A resize can interrupt a rename. Keep the same list off-screen until
  // the rail returns or the reader opens Conversations on the phone.
  const withList = (page: ReactNode) => (
    <>{developer && keepList && createPortal(list, conversations.host)}{page}</>
  );
  if (place.view === "list") {
    return withList(
      <div className="flex h-dvh flex-col">
        <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
          <div className="mx-auto flex h-12 w-full max-w-3xl items-center gap-1 px-4">
            <PlaceLink
              place={{ view: "thread", id: threads.current }}
              aria-label={t.back}
              className={ICON_LINK}
            >
              <ArrowLeft />
            </PlaceLink>
            <h1 className="font-semibold">Conversations</h1>
          </div>
        </header>
        {refusal && <Refusal reason={refusal} onDismiss={session.dismissRefusal} />}
        <main className="mx-auto flex min-h-0 w-full max-w-3xl flex-1 flex-col">
          {inbox !== undefined && tray.elsewhere.length > 0 && (
            <ThreadInbox key={inbox} tray={tray} current={() => threads.inboxStream() === inbox} />
          )}
          {conversations.slot}
        </main>
      </div>
    );
  }

  const actions = (
    <>
      {(developer || (threads.simple && id === MAIN_THREAD)) && (
        <>
          <PlaceLink place={{ view: "connections" }} aria-label={t.connections} title={t.connections} className={ICON_LINK}>
            <KeyRound />
          </PlaceLink>
          <PlaceLink place={{ view: "settings" }} aria-label={t.settings} title={t.settings} className={ICON_LINK}>
            <Gear />
          </PlaceLink>
        </>
      )}
      {developer && threads.usage && <UsageMeter usage={threads.usage} />}
      {developer && !sidebar && id !== undefined && (
        <PlaceLink place={{ view: "new" }} aria-label={t.newChat} className={ICON_LINK}>
          <Plus />
        </PlaceLink>
      )}
      {!threads.noSignIn && (
        <form method="post" action="/auth/sign-out" className={sidebar ? "ml-auto" : undefined}>
          <Button variant="ghost" size={sidebar ? "icon" : "small"} type="submit"
            aria-label={t.signOut} title={t.signOut} className="max-sm:min-w-11">
            <LogOut />
            {!sidebar && <span className="max-sm:hidden">{t.signOut}</span>}
          </Button>
        </form>
      )}
    </>
  );
  const chatStatus = status === "open" && id !== undefined && !threads.live(id)
    ? threads.replaying(id) ? "replaying" : "connecting"
    : status;
  const chat = (
    <div className="flex h-dvh *:max-h-full">
      {sidebar && (
        <aside className="workspace-sidebar flex w-72 shrink-0 flex-col border-r bg-muted/35">
          <PlaceLink place={{ view: "list" }} title={t.allThreads}
            className="flex min-h-12 items-center gap-2 border-b px-4 text-sm font-semibold hover:bg-accent">
            <Menu className="size-4" />
            Conversations
          </PlaceLink>
          {conversations.slot}
          <div className="flex shrink-0 flex-wrap items-center gap-1 border-t p-2 text-foreground/75">
            {controls.slot}
          </div>
        </aside>
      )}
      {/* One per thread: its draft, scroll and menus are its own. */}
      <ChatView
        key={id ?? "new"}
        id={id}
        chat={id === undefined ? new Chat() : (threads.chatOf(id) ?? new Chat(id))}
        status={chatStatus}
        socketSignal={session.socketSignal}
        send={send}
        acceptsReview={session.acceptsReview}
        fileStream={session.fileStream}
        getOverview={() => id === undefined ? undefined : session.overview(id)}
        getPreview={(child) => id === undefined ? undefined : session.preview(id, child)}
        previewPending={(child, key) => id !== undefined && session.previewPending(id, child, key)}
        create={session.create}
        sendMessage={session.sendMessage}
        delivery={id === undefined ? undefined : session.delivery(id)}
        reviewed={session.reviewed}
        draftModel={id === undefined ? undefined : models.get(id)}
        pickModel={(model) => {
          if (id === undefined) return;
          setModels((previous) => {
            const next = new Map(previous);
            if (model === undefined) next.delete(id);
            else next.set(id, model);
            return next;
          });
        }}
        creatingText={threads.creatingText()}
        creatingFiles={threads.creatingFiles()}
        fileLimit={threads.fileLimit}
        providers={threads.providers}
        summary={id === undefined ? undefined : threads.summary(id)}
        listed={stream !== undefined}
        kept={kept}
        sidebar={sidebar}
        refusal={refusal}
        onDismiss={session.dismissRefusal}
        tray={tray}
        workspaceActions={sidebar ? null : controls.slot}
        noSignIn={threads.noSignIn}
        simple={threads.simple}
      />
      {createPortal(actions, controls.host)}
    </div>
  );

  const page = showHere ? <MachineFrame>{chat}</MachineFrame> : chat;
  if (place.view !== "new" || place.fromMachine || !localPage(location.hostname) ||
    openedMachine(document.cookie)) return withList(page);

  const resume = threads.pendingCreate() !== undefined || !!kept.drafts.get(undefined) || !!kept.choice ||
    !!kept.files.get(undefined)?.items.length || !!kept.quotes.get(undefined)?.items.length;
  const unsaved = [...kept.drafts.values()].some(Boolean) || models.size > 0 ||
    [...kept.files.values(), ...kept.quotes.values()].some(draft => draft.items.length > 0);
  return withList(
    <NewConversation
      thread={threads.current}
      session={session}
      socket={session.machineSignal}
      resume={resume}
      unsaved={unsaved}
      onHere={() => { setAttempt(undefined); setShowHere(true); }}
      onRemote={setAttempt}
    >
      {page}
    </NewConversation>
  );
}
