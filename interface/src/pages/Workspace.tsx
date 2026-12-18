// The pages of the signed-in user: `/`, `/t/<id>`, `/threads` (the thread list, the whole screen
// on a phone) and `/new`. From `md` up the list sits beside the chat from the first thread.
// The simple mode has one conversation: `/threads` and `/new` lead to it.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ArrowLeft, Gear, KeyRound, LogOut } from "../components/icons";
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
import { hrefOf, navigate, navigationIndex, type Place } from "../router";
import { Session, socketUrl } from "../session";
import { ChatView, type Kept } from "./ChatView";
import { NewConversation } from "./NewConversation";
import { Settings } from "./Settings";
import { SettingsFrame } from "./SettingsFrame";
import { UsagePage } from "./Usage";
import { useNodeSettings } from "./useNodeSettings";
import { DRAWER_ID, WorkspaceDrawer, workspaceFocusable } from "./WorkspaceDrawer";
import { RAIL_ID, RailGlyph, useRailVisibility, WorkspaceRail } from "./WorkspaceRail";
import "./workspace-frame.css";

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
        current.closest(".workspace-sidebar, .workspace-drawer") || host.contains(current) ||
        current.matches("[data-workspace-conversations]")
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
      target = document.getElementById("thread-new");
    } else if (host.contains(previous)) {
      target = previous;
    } else if (parked?.link === previous) {
      target = parked.field;
    } else if (previous.closest(".workspace-sidebar, .workspace-drawer")) {
      target = previous;
    }
    if (workspaceFocusable(target)) {
      target.focus();
      return;
    }
    // A rail-only field yields to Conversations. A return belongs to that
    // exact link, not to another conversation or a newly mounted toolbar.
    const link = document.querySelector<HTMLElement>(narrow ? ".workspace-mobile-toggle" : ".workspace-sidebar .workspace-brand") ??
      document.querySelector<HTMLElement>("[data-workspace-conversations]");
    if (narrow && link) resume.current = { link, field: previous };
    if (workspaceFocusable(link)) link.focus();
  }, [host, narrow]);
  return { narrow, controls, resume };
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

const noSend = () => false;

export function Workspace({ place: route, session }: { place: Place; session: Session }) {
  useSyncExternalStore(session.subscribe, session.snapshot);
  const { narrow, controls, resume: pausedFocus } = useWorkspaceLayout();
  const conversations = useWorkspaceSlot("contents");
  const [railExpanded, setRailExpanded] = useRailVisibility();
  const railToggle = useRef<HTMLButtonElement>(null);
  const [drawerRoute, setDrawerRoute] = useState<string>();
  const developer = session.threads.simple === false;
  const section = route.view === "connections" || route.view === "settings" || route.view === "administration"
    ? route.view : undefined;
  const settingsOpen = section !== undefined || route.view === "usage";
  const origin = useRef<{ place: Place; index: number } | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const hadBackdrop = useRef(false);
  const background = settingsOpen && developer ? origin.current : null;
  const place = background?.place ?? route;
  const address = hrefOf(place);
  const drawerOpen = narrow && developer && !settingsOpen && drawerRoute === address;
  const covered = drawerOpen || !!background;
  useLayoutEffect(() => {
    if (settingsOpen) {
      if (background) hadBackdrop.current = true;
      return;
    }
    if (hadBackdrop.current) {
      const current = document.activeElement;
      const source = opener.current;
      if (current === document.body || !current?.isConnected || current.closest("dialog")) {
        const next = workspaceFocusable(source) ? source : document.querySelector<HTMLElement>("[data-workspace-conversations]");
        if (workspaceFocusable(next)) next.focus({ preventScroll: true });
      }
      hadBackdrop.current = false;
      opener.current = null;
    }
    origin.current = developer ? { place: route, index: navigationIndex() } : null;
  }, [background, developer, route, settingsOpen]);
  useLayoutEffect(() => {
    if (drawerRoute !== undefined && !drawerOpen) setDrawerRoute(undefined);
  }, [drawerRoute, drawerOpen]);
  // A phone need not render every row before the first visit to the list.
  const showList = (!narrow && railExpanded) || place.view === "list" || drawerOpen;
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
  const { threads, status } = session;
  const send = settingsOpen ? noSend : session.send;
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
    if (!settingsOpen && id !== undefined) session.show(id);
  }, [session, id, settingsOpen]);

  const rows = threads.rows();
  const snoozed = threads.rows("snoozed");
  const settled = threads.rows("settled");
  const archived = threads.rows("archived");
  // Seeing a reply belongs to the displayed conversation, not to the presence
  // of a sidebar. A replacement hello can arrive before the next redraw.
  const stream = id === undefined ? undefined : threads.listedStream(id);
  useEffect(() => {
    if (covered || threads.simple !== false || id === undefined || stream === undefined) return;
    const row = [rows, snoozed, settled, archived].flat().find(({ summary }) => summary.id === id);
    if (!row) return;
    const shownAddress = location.pathname + location.search;
    const look = () => {
      if (location.pathname + location.search === shownAddress && !document.querySelector(".workspace-frame[inert]") &&
        document.visibilityState === "visible" && threads.listedStream(id) === stream &&
        threads.summary(id) === row.summary) row.see();
    };
    look();
    document.addEventListener("visibilitychange", look);
    return () => document.removeEventListener("visibilitychange", look);
  });
  // The shown thread's open cards from its chat, the others' from the list.
  const tray = session.tray(id);
  const inbox = place.view === "list" || drawerOpen ? threads.inboxStream() : undefined;
  const inboxTray = drawerOpen ? session.tray(undefined) : tray;
  const requests = inbox !== undefined && inboxTray.elsewhere.length > 0
    ? <ThreadInbox key={inbox} tray={inboxTray} current={() => threads.inboxStream() === inbox} />
    : null;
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
      coversCurrent={covered}
      onFollow={drawerOpen ? () => setDrawerRoute(undefined) : undefined}
      open={status === "open" && showList && !settingsOpen}
      send={send}
      onFold={session.setFolded}
    />
  );
  const { t, language } = useLanguage();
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

  const desktopRail = developer && !narrow;
  const sidebar = desktopRail && railExpanded;
  const collapse = () => {
    railToggle.current?.focus({ preventScroll: true });
    setRailExpanded(false);
  };
  // Keep the actual conversation behind the dialog, not a second route or
  // a reconstructed frame. A directly opened Settings address has no backdrop.
  const settings = settingsOpen ? (
    <SettingsFrame thread={threads.current} section={section ?? "usage"} sidebar={desktopRail}
      {...(background ? {
        returnPlace: background.place,
        onDismiss: () => {
          const steps = navigationIndex() - background.index;
          if (steps > 0) history.go(-steps);
          else navigate(background.place, true);
        },
      } : {})}>
      {section
        ? <Settings section={section} simple={threads.simple} node={nodeSettings} />
        : <UsagePage status={status} usage={threads.usage} />}
    </SettingsFrame>
  ) : null;
  if (settingsOpen && !background) return settings;

  // A resize can interrupt a rename. Keep the same list off-screen until
  // the rail returns or the reader opens Conversations on the phone.
  const withList = (page: ReactNode) => (
    <>{developer && keepList && createPortal(list, conversations.host)}{page}{settings}</>
  );
  if (place.view === "list") {
    return withList(
      <div className="flex h-dvh flex-col" inert={covered || undefined} aria-hidden={covered || undefined}>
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
          {requests}
          {conversations.slot}
        </main>
      </div>
    );
  }

  const actions = (
    <>
      {(developer || (threads.simple && id === MAIN_THREAD)) && (
        <>
          <PlaceLink place={{ view: "settings" }} aria-label={t.settings} title={t.settings} className={ICON_LINK}>
            <Gear />
          </PlaceLink>
          <PlaceLink place={{ view: "connections" }} aria-label={t.connections} title={t.connections} className={ICON_LINK}>
            <KeyRound />
          </PlaceLink>
        </>
      )}
      {developer && threads.usage && <UsageMeter usage={threads.usage} iconOnly />}
      {!threads.noSignIn && (
        <form method="post" action="/auth/sign-out" className={developer ? "ml-auto" : undefined}>
          <Button variant="ghost" size={developer ? "icon" : "small"} type="submit"
            aria-label={t.signOut} title={t.signOut} className="max-sm:min-w-11">
            <LogOut />
            {!developer && <span className="max-sm:hidden">{t.signOut}</span>}
          </Button>
        </form>
      )}
    </>
  );
  const chatStatus = status === "open" && id !== undefined && !threads.live(id)
    ? threads.replaying(id) ? "replaying" : "connecting"
    : status;
  const chat = (
    <div className="workspace-frame flex h-dvh *:max-h-full" data-rail={desktopRail ? (sidebar ? "open" : "closed") : undefined}
      inert={covered || undefined} aria-hidden={covered || undefined}
      onClickCapture={(event) => {
        if (event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey ||
          !(event.target instanceof Element)) return;
        const link = event.target.closest<HTMLAnchorElement>("a[href]");
        if (link?.matches('a[href="/settings"], a[href="/connections"], a[href^="/settings?section="]')) opener.current = link;
      }}>
      {desktopRail && (
        <button
          ref={railToggle}
          type="button"
          className="workspace-rail-toggle"
          aria-label={language === "fr" ? "Basculer les conversations" : "Toggle conversation sidebar"}
          aria-expanded={sidebar}
          aria-controls={sidebar ? RAIL_ID : undefined}
          data-workspace-conversations=""
          onClick={() => setRailExpanded(!railExpanded)}
        >
          <RailGlyph />
        </button>
      )}
      {sidebar && <WorkspaceRail actions={controls.slot} collapse={collapse}>{conversations.slot}</WorkspaceRail>}
      {/* One per thread: its draft, scroll and menus are its own. */}
      <ChatView
        key={id ?? "new"}
        id={id}
        chat={id === undefined ? new Chat() : (threads.chatOf(id) ?? new Chat(id))}
        status={chatStatus}
        socketSignal={session.socketSignal}
        send={covered ? noSend : send}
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
        sidebar={desktopRail}
        refusal={refusal}
        onDismiss={session.dismissRefusal}
        tray={tray}
        workspaceActions={developer ? null : controls.slot}
        covered={covered}
        workspaceNavigation={narrow && developer ? (
          <button type="button" className="chat-nav workspace-mobile-toggle" aria-label="Conversations"
            aria-haspopup="dialog" aria-expanded={drawerOpen} aria-controls={drawerOpen ? DRAWER_ID : undefined}
            data-workspace-conversations="" onClick={() => setDrawerRoute(address)}>
            <RailGlyph />
          </button>
        ) : undefined}
        noSignIn={threads.noSignIn}
        simple={threads.simple}
      />
      {createPortal(actions, controls.host)}
    </div>
  );

  const page = showHere ? <MachineFrame>{chat}</MachineFrame> : chat;
  const withDrawer = (content: ReactNode) => withList(
    <>
      {content}
      {drawerOpen && (
        <WorkspaceDrawer actions={controls.slot} firstFocus={pausedFocus.current?.field ?? null}
          dismiss={() => setDrawerRoute(undefined)}>
          {requests}
          {conversations.slot}
        </WorkspaceDrawer>
      )}
    </>
  );
  if (place.view !== "new" || place.fromMachine || !localPage(location.hostname) ||
    openedMachine(document.cookie)) return withDrawer(page);

  const resume = threads.pendingCreate() !== undefined || !!kept.drafts.get(undefined) || !!kept.choice ||
    !!kept.files.get(undefined)?.items.length || !!kept.quotes.get(undefined)?.items.length;
  const unsaved = [...kept.drafts.values()].some(Boolean) || models.size > 0 ||
    [...kept.files.values(), ...kept.quotes.values()].some(draft => draft.items.length > 0);
  return withDrawer(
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
