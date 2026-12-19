// The machines that this node accepts and the nodes that it links to, as `/auth/machines`
// gives them.

import { dateTime, type Language } from "./language";
import { messages } from "./messages";

export type Peer = {
  id: string;
  name: string;
  platform: string;
  connected: boolean;
  /** A legacy connection can still open, but not directly into a new conversation. */
  can_start?: boolean;
  /** The address that the machine used to connect. */
  route: string | null;
  last_seen: string | null;
};

export type NodeLink = {
  name: string;
  routes: string[];
  /** The route of the open connection. */
  active: string | null;
  problem: "unreachable" | "rejected" | "refused" | null;
};

export type Machines = {
  peers: Peer[];
  links: NodeLink[];
  /** False unless the page is on the node itself, at a loopback address. */
  can_open: boolean;
};

export function isMachines(value: unknown): value is Machines {
  const machines = value as Partial<Machines> | null;
  return Array.isArray(machines?.peers) && Array.isArray(machines.links);
}

export async function readMachines(signal?: AbortSignal, { allowLegacy404 = false } = {}): Promise<Machines> {
  const response = await fetch("/auth/machines", { signal, redirect: "error", cache: "no-store" });
  // An older node without machine discovery has no remote destinations to offer.
  if (allowLegacy404 && response.status === 404) return { peers: [], links: [], can_open: false };
  if (!response.ok) throw new Error("Cannot list the machines");
  const answer: unknown = await response.json();
  if (!isMachines(answer)) throw new Error("Cannot list the machines");
  return answer;
}

/** Never send a draft, a file or a return address to the handover endpoint. */
export async function machineEntry(id: string, action: "open" | "new", signal: AbortSignal): Promise<string> {
  const path = `/auth/machines/${encodeURIComponent(id)}/${action}`;
  const response = await fetch(path, { method: "POST", redirect: "error", signal });
  if (!response.ok) throw new Error("Refused");
  const { url } = await response.json();
  if (!isMachineEntry(url, id, location)) throw new Error("Invalid machine address");
  return url;
}

/** Only loopback pages can offer a handover. The node still decides on every request. */
export function localPage(host: string): boolean {
  return host === "localhost" || host === "[::1]" || /^127(?:\.\d{1,3}){3}$/.test(host);
}

// The pairing service assigns canonical UUIDs, which become browser origin labels.
const NODE_ID = /^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/;

/** An invalid list cannot tell us that this is the only destination. */
export function destinations(list: Machines): Peer[] | undefined {
  if (list.can_open === false) return [];
  if (list.can_open !== true) return;
  const ids = new Set<string>();
  const peers: Peer[] = [];
  for (const peer of list.peers) {
    if (!peer || typeof peer.id !== "string" || !NODE_ID.test(peer.id) || ids.has(peer.id) ||
      typeof peer.name !== "string" || !peer.name.trim() || typeof peer.connected !== "boolean" ||
      (peer.can_start !== undefined && typeof peer.can_start !== "boolean")) return;
    ids.add(peer.id);
    if (peer.connected && peer.can_start) peers.push(peer);
  }
  return peers;
}

/** Only the selected machine's one-use entry point, on this node's listener. */
export function isMachineEntry(value: unknown, id: string, page: Location): value is string {
  if (typeof value !== "string" || !URL.canParse(value)) return false;
  const url = new URL(value);
  return url.protocol === page.protocol && url.hostname === `${id}.localhost` && url.port === page.port &&
    !url.username && !url.password && !url.hash && url.pathname === "/auth/machines/enter" &&
    url.searchParams.size === 1 && !!url.searchParams.get("token");
}

export function peerState(peer: Peer, language: Language = "fr"): string {
  const t = messages[language];
  if (peer.connected) return peer.route ? t.connectedVia(peer.route) : t.connected;
  if (!peer.last_seen) return t.neverConnected;
  return t.offline(dateTime(peer.last_seen, language));
}

export function linkState(link: NodeLink, language: Language = "fr"): string {
  const t = messages[language];
  if (link.active) return t.activeLink(link.active);
  if (link.problem === "refused") return t.refused;
  if (link.problem === "rejected") return t.rejected;
  if (link.problem === "unreachable") return t.unreachable;
  return t.connecting;
}

/** The value of the cookie `name`, decoded. */
function cookie(cookies: string, name: string): string | undefined {
  const value = cookies
    .split(";")
    .map((pair) => pair.trim())
    .find((pair) => pair.startsWith(`${name}=`))
    ?.slice(name.length + 1);
  if (!value) return undefined;
  try {
    return decodeURIComponent(value);
  } catch {
    return undefined;
  }
}

/** The machine that another node shows on this origin, and that node, from the cookies it set. */
export function openedMachine(cookies: string): { name: string; home: string | undefined } | undefined {
  const name = cookie(cookies, "fronde_peer_name");
  if (name === undefined) return undefined;
  const home = cookie(cookies, "fronde_peer_origin");
  // The machine can write its cookies: only a web address becomes a link.
  return { name, home: home && /^https?:\/\//.test(home) ? home : undefined };
}
