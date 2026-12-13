// The pages of the signed-in user: `/`, `/t/<id>`, `/threads` (the thread list, the whole screen
// on a phone) and `/new`. From `md` up the list sits beside the chat once there is more than one
// thread. The simple mode has one conversation: `/threads` and `/new` lead to it.

import { useEffect, useState, useSyncExternalStore } from "react";
import { ArrowLeft } from "../components/icons";
import { MachineFrame, PeerFrame } from "../components/PeerFrame";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Refusal } from "../components/Refusal";
import { ThreadInbox } from "../components/ThreadInbox";
import { ThreadList } from "../components/ThreadList";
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
import { UsagePage } from "./Usage";
import { useNodeSettings } from "./useNodeSettings";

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
      open={status === "open"}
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

  // Limits come with the socket, not the writable node settings.
  if (place.view === "usage") {
    return <UsagePage thread={threads.current} status={status} usage={threads.usage} />;
  }

  if (section) {
    return <Settings thread={threads.current} section={section} simple={threads.simple} node={nodeSettings} />;
  }

  if (place.view === "list") {
    return (
      <div className="flex h-dvh flex-col">
        <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
          <div className="mx-auto flex h-12 w-full max-w-3xl items-center gap-1 px-4">
            <PlaceLink
              place={{ view: "thread", id: threads.current }}
              aria-label="Retour à la conversation"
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
          {list}
        </main>
      </div>
    );
  }

  const sidebar = threads.simple === false && threads.list.length > 1;
  const chatStatus = status === "open" && id !== undefined && !threads.live(id)
    ? threads.replaying(id) ? "replaying" : "connecting"
    : status;
  const chat = (
    <div className="flex h-dvh *:max-h-full">
      {sidebar && <aside className="hidden w-72 shrink-0 flex-col border-r md:flex">{list}</aside>}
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
        listed={id !== undefined && threads.listedStream(id) !== undefined}
        kept={kept}
        sidebar={sidebar}
        refusal={refusal}
        onDismiss={session.dismissRefusal}
        tray={tray}
        usage={threads.usage}
        noSignIn={threads.noSignIn}
        simple={threads.simple}
      />
    </div>
  );

  const page = showHere ? <MachineFrame>{chat}</MachineFrame> : chat;
  if (place.view !== "new" || place.fromMachine || !localPage(location.hostname) ||
    openedMachine(document.cookie)) return page;

  const resume = threads.pendingCreate() !== undefined || !!kept.drafts.get(undefined) || !!kept.choice ||
    !!kept.files.get(undefined)?.items.length || !!kept.quotes.get(undefined)?.items.length;
  const unsaved = [...kept.drafts.values()].some(Boolean) || models.size > 0 ||
    [...kept.files.values(), ...kept.quotes.values()].some(draft => draft.items.length > 0);
  return (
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
