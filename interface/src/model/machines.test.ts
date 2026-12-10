import { describe, expect, it } from "vitest";
import { isMachines, linkState, peerName, peerState, type NodeLink, type Peer } from "./machines";

const peer: Peer = {
  id: "n1",
  name: "laptop",
  platform: "linux",
  connected: false,
  route: null,
  last_seen: null,
};
const link: NodeLink = { name: "desktop", routes: ["https://a.example"], active: null, problem: null };

describe("machines", () => {
  it("says the state of a paired machine", () => {
    expect(peerState({ ...peer, connected: true, route: "192.168.1.10:8484" })).toBe(
      "Connectée par 192.168.1.10:8484",
    );
    expect(peerState(peer)).toBe("Jamais connectée");
    expect(peerState({ ...peer, last_seen: "2026-12-09T14:00:00Z" })).toMatch(/^Hors ligne, vue le /);
  });

  it("says the state of a link", () => {
    expect(linkState({ ...link, active: "https://a.example", problem: "unreachable" })).toBe(
      "Connecté par https://a.example",
    );
    expect(linkState(link)).toBe("Connexion…");
    expect(linkState({ ...link, problem: "refused" })).toMatch(/^Refusé/);
    expect(linkState({ ...link, problem: "rejected" })).toMatch(/^Connexion rejetée/);
    expect(linkState({ ...link, problem: "unreachable" })).toBe("Aucune adresse ne répond");
  });

  it("reads the open machine from the cookies", () => {
    expect(peerName("a=1; fronde_peer_name=mon%20portable; b=2")).toBe("mon portable");
    expect(peerName("fronde_peer=n1")).toBeUndefined();
    expect(peerName("fronde_peer_name=")).toBeUndefined();
    expect(peerName("fronde_peer_name=%E0%A4%A")).toBeUndefined();
  });

  it("recognises the answer of the node", () => {
    expect(isMachines({ peers: [], links: [], can_open: true })).toBe(true);
    expect(isMachines([])).toBe(false);
    expect(isMachines(null)).toBe(false);
  });
});
