// Pick a machine before mounting the composer: adding a file starts the upload immediately.
import { useLayoutEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { Button, Spinner } from "../components/primitives";
import { useLanguage } from "../Language";
import { destinations, machineEntry, openedMachine, readMachines, type Machines, type Peer } from "../model/machines";
import type { ThreadId } from "../protocol/generated";
import type { Session } from "../session";

type Props = {
  thread: ThreadId;
  session: Session;
  socket: AbortSignal | null | undefined;
  resume: boolean;
  unsaved: boolean;
  onHere: () => void;
  onRemote: (socket: AbortSignal) => void;
  children: ReactNode;
};

const REFRESH = 5_000;
type Offer = { socket: AbortSignal; peers: Peer[] | undefined };
type Opening = { peer: Peer; cancel: AbortController };
const includes = (peers: Peer[] | undefined, target: Peer) => peers?.some(peer => peer.id === target.id && peer.name === target.name);

// Compare what the reader sees, but keep the name from discovery for the handover checks.
const displayKey = (name: string) => name.normalize("NFC").trim().replace(/\s+/gu, " ");

function namesNeedingIds(peers: Peer[], here: string) {
  const seen = new Set([displayKey(here)]);
  const qualify = new Set<string>();
  for (const peer of peers) {
    const name = displayKey(peer.name);
    if (seen.has(name)) qualify.add(name);
    seen.add(name);
    // A literal machine name can itself look like another machine's name with an ID.
    qualify.add(`${name} · ${peer.id}`);
  }
  return qualify;
}

function restoreNewTrigger(event: MouseEvent<HTMLAnchorElement>) {
  const link = event.currentTarget;
  if (event.button !== 0 || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey ||
      document.activeElement !== link) return;
  const destination = link.href;
  // The keyboard target disappears when the chooser closes. Restore its
  // launcher, unless the browser or a newer interaction already gave focus.
  requestAnimationFrame(() => {
    if (location.href !== destination || document.activeElement !== document.body) return;
    const available = (element: HTMLElement) =>
      !element.closest(":disabled, [hidden], [inert], [aria-hidden=true], [aria-disabled=true]") &&
      element.checkVisibility?.({ visibilityProperty: true }) !== false;
    const launchers = document.querySelectorAll<HTMLElement>('#thread-new, .workspace-actions a[href="/new"]');
    const target = Array.from(launchers).find(available) ??
      Array.from(document.querySelectorAll<HTMLElement>('[data-workspace-conversations], .chat-nav[href="/threads"]')).find(available);
    target?.focus();
  });
}


export function NewConversation({ thread, session, socket, resume, unsaved, onHere, onRemote, children }: Props) {
  const { t } = useLanguage();
  // A new draft already in progress belongs to this page, even after a refusal or a reconnect.
  const [here, setHere] = useState(resume || socket === null);
  const [offer, setOffer] = useState<Offer>();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const latest = useRef<Offer | undefined>(undefined);
  const opening = useRef<Opening | undefined>(undefined);
  const hidden = useRef(false);

  // Keep the click guard current even between a refresh and React painting its result.
  function publish(next: Offer) {
    latest.current = next;
    setOffer(next);
  }

  useLayoutEffect(() => {
    // + can precede a reconnect's local-only hello. Never unlock a withdrawn offer.
    if (!here && socket === null && session.machineSignal === null && !latest.current) setHere(true);
    if (here || !socket || socket.aborted) return;
    let reading: AbortController | undefined;
    const withdraw = () => {
      opening.current?.cancel.abort();
      opening.current = undefined;
      setBusy(false);
      setFailed(true);
    };
    const disconnect = () => {
      reading?.abort();
      reading = undefined;
      publish({ socket, peers: [] });
      withdraw();
    };
    const hide = () => {
      hidden.current = true;
      disconnect();
    };
    const refresh = async () => {
      if (reading || hidden.current || socket.aborted || session.machineSignal !== socket) return;
      const previous = latest.current;
      const load = new AbortController();
      reading = load;
      const signal = AbortSignal.any([socket, load.signal, AbortSignal.timeout(REFRESH)]);
      const peers = await readMachines(signal, { allowLegacy404: true }).then(destinations).catch(() => undefined);
      if (load.signal.aborted || socket.aborted || session.machineSignal !== socket) return;
      reading = undefined;
      // A refused handover is newer than a list that was already in flight.
      if (latest.current !== previous) return;
      // Only a known-empty first result may open the composer without a choice.
      // A failure or a previous offer keeps the destination explicit, even on a later empty list.
      if (!latest.current && peers?.length === 0) {
        setHere(true);
        return;
      }
      publish({ socket, peers });
      if (opening.current && !includes(peers, opening.current.peer)) withdraw();
    };
    const restore = () => {
      if (!hidden.current) return;
      hidden.current = false;
      void refresh();
    };
    socket.addEventListener("abort", disconnect);
    window.addEventListener("pagehide", hide);
    window.addEventListener("pageshow", restore);
    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH);
    return () => {
      socket.removeEventListener("abort", disconnect);
      window.removeEventListener("pagehide", hide);
      window.removeEventListener("pageshow", restore);
      clearInterval(timer);
      reading?.abort();
      opening.current?.cancel.abort();
      opening.current = undefined;
    };
  }, [here, socket, session]);

  if (here) return children;
  const live = socket && !socket.aborted && offer?.socket === socket && !hidden.current;
  const peers = offer?.peers ?? [];
  const qualify = namesNeedingIds(peers, t.usageNode);
  async function open(peer: Peer) {
    if (opening.current || unsaved || !socket || socket.aborted || latest.current !== offer || !live ||
      hidden.current || session.machineSignal !== socket || openedMachine(document.cookie)) return;
    const cancel = new AbortController();
    const signal = AbortSignal.any([socket, cancel.signal, AbortSignal.timeout(10_000)]);
    opening.current = { peer, cancel };
    onRemote(socket);
    setBusy(true);
    setFailed(false);
    // The label can change between polls, even while the node issues its one-use entry.
    const verify = (list: Machines) => {
      signal.throwIfAborted();
      if (session.machineSignal !== socket || openedMachine(document.cookie) || !includes(destinations(list), peer)) {
        throw new Error("Machine unavailable");
      }
    };
    try {
      verify(await readMachines(signal));
      const url = await machineEntry(peer.id, "new", signal);
      signal.throwIfAborted();
      verify(await readMachines(signal));
      location.assign(url);
    } catch {
      if (cancel.signal.aborted) return;
      const remaining = latest.current?.peers?.filter(other => other.id !== peer.id) ?? [];
      publish({ socket, peers: remaining });
      opening.current = undefined;
      setBusy(false);
      setFailed(true);
    }
  }

  return (
    <main className="chat-machine-entry flex h-dvh flex-col overflow-y-auto px-4 pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]"
      onDragOver={event => event.preventDefault()} onDrop={event => event.preventDefault()}>
      <div className="chat-machine-heading flex min-h-13 shrink-0 items-center gap-2">
        <PlaceLink place={{ view: "thread", id: thread }} className={ICON_LINK} aria-label={t.back} onClick={restoreNewTrigger}>
          <ArrowLeft />
        </PlaceLink>
        <h1 className="text-sm font-semibold">{t.newChat}</h1>
      </div>
      <div className="m-auto flex w-full max-w-md flex-col gap-3 py-4">
        {!live ? failed ? <p role="alert">{t.machineUnavailable}</p> : <p role="status">{t.connecting}</p> : (
          <>
            <h2 className="text-center text-2xl tracking-tight sm:text-3xl">{t.chooseMachine}</h2>
            <div className="chat-machine-card flex min-w-0 flex-col gap-3 p-3">
              <p className="text-sm text-muted-foreground">{t.machineReceivesFiles}</p>
              {(failed || !peers.length) && <p role="alert" className="text-sm">
                {offer.peers === undefined ? t.machinesFailed : failed ? t.machineUnavailable : t.noOtherMachine}
              </p>}
              <Button className="min-h-11" disabled={busy} onClick={() => {
                if (opening.current || socket.aborted || hidden.current || session.machineSignal !== socket) return;
                onHere();
                setHere(true);
              }}>{t.usageNode}</Button>
              {unsaved && peers.length > 0 ? (
                <p className="text-sm text-muted-foreground">{t.keepDrafts}</p>
              ) : peers.map(peer => {
                const label = qualify.has(displayKey(peer.name)) ? `${peer.name} · ${peer.id}` : peer.name;
                return (
                  <Button key={peer.id + ":" + peer.name} variant="outline" aria-label={t.newChatOn(label)} disabled={busy}
                    className="h-auto min-h-11 py-2 whitespace-normal md:h-auto" onClick={() => void open(peer)}>
                    <bdi className="min-w-0 wrap-anywhere">{label}</bdi>
                  </Button>
                );
              })}
              {busy && <p role="status" className="flex items-center gap-2 text-sm"><Spinner />{t.connecting}</p>}
            </div>
          </>
        )}
      </div>
    </main>
  );
}
