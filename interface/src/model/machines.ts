// The machines that this node accepts and the nodes that it links to, as `/auth/machines`
// gives them.

import { dateTime, type Language } from "./language";
import { messages } from "./messages";

export type Peer = {
  id: string;
  name: string;
  platform: string;
  connected: boolean;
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
