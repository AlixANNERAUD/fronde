// The machines that this node accepts and the nodes that it links to, as `/auth/machines`
// gives them.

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
  /** False on the page of a machine opened through another node. */
  can_open: boolean;
};

export function isMachines(value: unknown): value is Machines {
  const machines = value as Partial<Machines> | null;
  return Array.isArray(machines?.peers) && Array.isArray(machines.links);
}

const SEEN = new Intl.DateTimeFormat("fr", { dateStyle: "medium", timeStyle: "short" });

export function peerState(peer: Peer): string {
  if (peer.connected) return peer.route ? `Connectée par ${peer.route}` : "Connectée";
  if (!peer.last_seen) return "Jamais connectée";
  return `Hors ligne, vue le ${SEEN.format(new Date(peer.last_seen))}`;
}

export function linkState(link: NodeLink): string {
  if (link.active) return `Connecté par ${link.active}`;
  if (link.problem === "refused") return "Refusé : lie ce nœud à nouveau avec « fronde link »";
  if (link.problem === "rejected") return "Connexion rejetée : mets à jour le plus ancien des deux";
  if (link.problem === "unreachable") return "Aucune adresse ne répond";
  return "Connexion…";
}

/** The machine that this browser shows through another node, from the cookie that node set. */
export function peerName(cookies: string): string | undefined {
  const value = cookies
    .split(";")
    .map((pair) => pair.trim())
    .find((pair) => pair.startsWith("fronde_peer_name="))
    ?.slice("fronde_peer_name=".length);
  if (!value) return undefined;
  try {
    return decodeURIComponent(value);
  } catch {
    return undefined;
  }
}
