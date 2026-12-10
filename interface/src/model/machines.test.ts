import { describe, expect, it } from "vitest";
import { isMachines, linkState, openedMachine, peerState, type NodeLink, type Peer } from "./machines";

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
    const cookies = "a=1; fronde_peer_name=mon%20portable; fronde_peer_origin=http%3A%2F%2Flocalhost%3A8484";
    expect(openedMachine(cookies)).toEqual({ name: "mon portable", home: "http://localhost:8484" });
    expect(openedMachine("fronde_peer_name=a; fronde_peer_origin=javascript%3Aalert(1)")).toEqual({
      name: "a",
      home: undefined,
    });
    expect(openedMachine("fronde_peer_origin=http%3A%2F%2Flocalhost")).toBeUndefined();
    expect(openedMachine("fronde_peer_name=")).toBeUndefined();
    expect(openedMachine("fronde_peer_name=%E0%A4%A")).toBeUndefined();
  });

  it("recognises the answer of the node", () => {
    expect(isMachines({ peers: [], links: [], can_open: true })).toBe(true);
    expect(isMachines([])).toBe(false);
    expect(isMachines(null)).toBe(false);
  });
});
