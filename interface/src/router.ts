// The addresses of the interface, followed with the browser's history: the node serves the same
// page for each.

import { useSyncExternalStore } from "react";
import { MAIN_THREAD, type ThreadId } from "./protocol/generated";

/** A page of a signed-in user. */
export type Place =
  | { view: "thread"; id: ThreadId }
  /** The thread list, the whole screen on a phone. */
  | { view: "list" }
  /** A chat whose first message makes a thread. */
  | { view: "new"; fromMachine?: true }
  | { view: "connections" }
  | { view: "settings" }
  | { view: "usage" }
  | { view: "administration" };

export type Page = Place | { view: "sign_in"; error: string };

export function pageOf(path: string, search = ""): Page {
  if (path === "/sign-in") {
    return { view: "sign_in", error: new URLSearchParams(search).get("error") ?? "" };
  }
  if (path === "/threads") return { view: "list" };
  if (path === "/new") return search === "from=machines" ? { view: "new", fromMachine: true } : { view: "new" };
  if (path === "/connections") return { view: "connections" };
  if (path === "/settings") {
    const section = new URLSearchParams(search).get("section");
    if (section === "usage" || section === "administration") return { view: section };
    return { view: "settings" };
  }
  const thread = /^\/t\/(\d+)$/.exec(path);
  return { view: "thread", id: thread ? Number(thread[1]) : MAIN_THREAD };
}

export function hrefOf(place: Place): string {
  if (place.view === "list") return "/threads";
  if (place.view === "new") return place.fromMachine ? "/new?from=machines" : "/new";
  if (place.view === "connections") return "/connections";
  if (place.view === "settings") return "/settings";
  if (place.view === "administration" || place.view === "usage") return `/settings?section=${place.view}`;
  return place.id === MAIN_THREAD ? "/" : `/t/${place.id}`;
}

/** Only app navigations in this document can be counted back to an opener. */
const historyRun = String(Date.now()) + ":" + String(Math.random());
export function navigationIndex(): number {
  const state = history.state;
  return state?.frondeRun === historyRun && Number.isSafeInteger(state.frondeIndex) ? state.frondeIndex : 0;
}

/** `replace`: the current address leaves the history, as after a redirect. */
export function navigate(place: Place, replace = false): void {
  const index = navigationIndex() + (replace ? 0 : 1);
  history[replace ? "replaceState" : "pushState"]({ frondeRun: historyRun, frondeIndex: index }, "", hrefOf(place));
  dispatchEvent(new PopStateEvent("popstate"));
}

function subscribe(listener: () => void) {
  addEventListener("popstate", listener);
  return () => removeEventListener("popstate", listener);
}

/** The path and query of the address, following the history. */
export function useAddress(): string {
  return useSyncExternalStore(subscribe, () => location.pathname + location.search);
}
