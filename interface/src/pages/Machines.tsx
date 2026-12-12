// The machines section of « Mes connexions »: the machines that link to this node, and the
// centrals and nodes that this node links to.

import { useCallback, useEffect, useState } from "react";
import { useLanguage } from "../Language";
import { isMachineEntry, isMachines, linkState, peerState, type Machines as State, type Peer } from "../model/machines";

const REFRESH = 5_000;
const BUTTON =
  "inline-flex min-h-11 items-center rounded-md border px-3 text-sm outline-none hover:bg-accent hover:text-accent-foreground focus-visible:outline-hidden focus-visible:ring-[3px] focus-visible:ring-ring/50 disabled:opacity-50 md:min-h-9";

const leave = (url: string) => location.assign(url);
type Opening = { id: string; action: "open" | "new" };

/** `go`: leaves the app for `url`. */
export function Machines({ go = leave }: { go?: (url: string) => void }) {
  const { t, language } = useLanguage();
  const [state, setState] = useState<State>();
  const [failed, setFailed] = useState<"machinesFailed" | "actionFailed" | "machineUnavailable">();
  const [opening, setOpening] = useState<Opening>();
  const [code, setCode] = useState<string>();

  const load = useCallback(async (signal?: AbortSignal) => {
    const response = await fetch("/auth/machines", { signal });
    if (!response.ok) throw new Error("Cannot list the machines");
    const answer: unknown = await response.json();
    if (!isMachines(answer)) throw new Error("Cannot list the machines");
    if (!signal?.aborted) {
      setState(answer);
      setFailed((error) => error === "machinesFailed" ? undefined : error);
    }
  }, []);

  useEffect(() => {
    const controller = new AbortController();
    const refresh = () =>
      load(controller.signal).catch(() => {
        if (!controller.signal.aborted) {
          setState(undefined);
          setFailed("machinesFailed");
        }
      });
    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH);
    return () => {
      controller.abort();
      clearInterval(timer);
    };
  }, [load]);

  async function act(path: string) {
    setFailed(undefined);
    const response = await fetch(path, { method: "POST" });
    if (!response.ok) throw new Error("Refused");
    return response;
  }

  const fail = () => setFailed("actionFailed");

  async function addMachine() {
    const response = await act("/auth/machines/code");
    const { code } = (await response.json()) as { code: string };
    setCode(code);
  }

  async function remove(peer: Peer) {
    if (!confirm(t.removeMachine(peer.name))) return;
    await act(`/auth/machines/${encodeURIComponent(peer.id)}/remove`);
    await load();
  }

  function open(id: string, action: Opening["action"]) {
    setFailed(undefined);
    setOpening({ id, action });
  }

  // Leaving the page or losing the selected machine cancels the navigation, even after a slow POST.
  const available = state?.can_open && state.peers.some((peer) =>
    peer.id === opening?.id && peer.connected && (opening.action === "open" || peer.can_start === true)
  );
  useEffect(() => {
    if (!opening) return;
    if (!available) {
      setFailed("machineUnavailable");
      setOpening(undefined);
      return;
    }
    const { id, action } = opening;
    const controller = new AbortController();
    const { signal } = controller;
    async function follow() {
      const path = `/auth/machines/${encodeURIComponent(id)}/${action}`;
      const response = await fetch(path, { method: "POST", redirect: "error", signal });
      if (!response.ok) throw new Error("Refused");
      const { url } = await response.json();
      if (!isMachineEntry(url, id, location)) throw new Error("Invalid machine address");
      if (!signal.aborted) go(url);
    }
    void follow().catch(() => {
      if (!signal.aborted) setFailed("machineUnavailable");
    }).finally(() => {
      if (!signal.aborted) setOpening(undefined);
    });
    return () => controller.abort();
  }, [opening, available, go]);

  return (
    <section aria-labelledby="machines">
      <h2 id="machines" className="mb-3 text-lg font-semibold">{t.machines}</h2>
      {failed && <p role="alert">{t[failed]}</p>}
      {!failed && !state && <p role="status">{t.loading}</p>}
      {state && (
        <>
          {state.peers.length === 0 && <p>{t.noMachines}</p>}
          {state.peers.length > 0 && !state.can_open && (
            <p className="text-sm text-muted-foreground">
              {t.localhostOnly}
            </p>
          )}
          {state.peers.length > 0 && (
            <ul className="divide-y">
              {state.peers.map((peer) => (
                <li key={peer.id} className="flex flex-wrap items-center gap-2 py-3">
                  <div className="min-w-0 flex-1 basis-40 wrap-break-word">
                    <h3 className="font-medium">{peer.name}</h3>
                    <p className="text-sm text-muted-foreground">
                      {peer.platform} · {peerState(peer, language)}
                    </p>
                  </div>
                  {state.can_open && peer.connected && (
                    <button type="button" className={BUTTON} disabled={!!opening} onClick={() => open(peer.id, "open")}>
                      {t.open}
                    </button>
                  )}
                  {state.can_open && peer.connected && peer.can_start === true && (
                    <button
                      type="button"
                      aria-label={t.newChatOn(peer.name)}
                      className={BUTTON}
                      disabled={!!opening}
                      onClick={() => open(peer.id, "new")}
                    >
                      {t.newChat}
                    </button>
                  )}
                  <button type="button" className={BUTTON} disabled={!!opening} onClick={() => void remove(peer).catch(fail)}>
                    {t.remove}
                  </button>
                </li>
              ))}
            </ul>
          )}
          <button type="button" className={`${BUTTON} mt-2`} onClick={() => void addMachine().catch(fail)}>
            {t.addMachine}
          </button>
          {code && (
            <div className="mt-2 rounded-md border p-3 text-sm">
              <p>{t.codeValidity}</p>
              <p className="my-1 font-mono text-lg">{code}</p>
              <p>{t.linkCommand}</p>
              <code className="block wrap-break-word">
                fronde link &lt;{t.nodeAddress}&gt; --code {code} --config fronde.toml
              </code>
              <p className="mt-1">{t.addRoute}</p>
            </div>
          )}
          {state.links.length > 0 && (
            <>
              <h3 className="mt-6 font-medium">{t.links}</h3>
              <ul className="divide-y">
                {state.links.map((link) => (
                  <li key={link.name} className="py-3 wrap-break-word">
                    <h4 className="font-medium">{link.name}</h4>
                    <p className="text-sm">{linkState(link, language)}</p>
                    <ol className="list-decimal pl-5 text-sm text-muted-foreground">
                      {link.routes.map((route) => (
                        <li key={route}>{route}</li>
                      ))}
                    </ol>
                  </li>
                ))}
              </ul>
            </>
          )}
        </>
      )}
    </section>
  );
}
