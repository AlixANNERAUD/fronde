import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PeerFrame } from "../components/PeerFrame";
import type { Machines as State } from "../model/machines";
import { Machines } from "./Machines";

const state: State = {
  can_open: true,
  peers: [
    { id: "n1", name: "portable", platform: "linux", connected: true, can_start: true, route: "10.0.0.2:8484", last_seen: null },
    { id: "n2", name: "serveur", platform: "linux", connected: false, route: null, last_seen: null },
  ],
  links: [
    {
      name: "maison",
      routes: ["http://192.168.1.10:8484", "https://fronde.example.test"],
      active: "https://fronde.example.test",
      problem: null,
    },
  ],
};

const entry = new URL("/auth/machines/enter?token=t", location.href);
entry.hostname = "n1.localhost";
const ENTRY = entry.href;

/** Answers `/auth/machines` with `list`, and a code to the code form. */
function node(list: State) {
  const fetched = vi.fn(async (path: string, init?: RequestInit) => {
    if (path === "/auth/machines/code") return Response.json({ code: "K7Q2-ABCD-EF12" });
    if (path.endsWith("/open") || path.endsWith("/new")) return Response.json({ url: ENTRY });
    if (init?.method === "POST") return new Response(null, { status: 204 });
    return Response.json(list);
  });
  vi.stubGlobal("fetch", fetched);
  return fetched;
}

describe("machines", () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    document.cookie = "fronde_peer_name=; Max-Age=0";
    document.cookie = "fronde_peer_origin=; Max-Age=0";
  });

  it("lists the paired machines and the links with the route in use", async () => {
    node(state);
    render(<Machines />);
    expect(await screen.findByRole("heading", { name: "portable" })).toBeTruthy();
    expect(screen.getByText("linux · Connectée par 10.0.0.2:8484")).toBeTruthy();
    expect(screen.getByText("linux · Jamais connectée")).toBeTruthy();
    expect(screen.getByText("Connecté par https://fronde.example.test")).toBeTruthy();
    expect(screen.getByText("http://192.168.1.10:8484")).toBeTruthy();
    // Only a connected machine opens.
    expect(screen.getAllByRole("button", { name: "Ouvrir" })).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: /Nouvelle conversation/ })).toHaveLength(1);
  });

  it("shows a code to pair a machine", async () => {
    const fetched = node(state);
    render(<Machines />);
    await userEvent.click(await screen.findByRole("button", { name: "Ajouter une machine" }));
    expect(await screen.findByText("K7Q2-ABCD-EF12")).toBeTruthy();
    expect(fetched).toHaveBeenCalledWith("/auth/machines/code", { method: "POST" });
  });

  it("opens a machine on its own origin", async () => {
    const fetched = node(state);
    const go = vi.fn();
    render(<Machines go={go} />);
    await userEvent.click(await screen.findByRole("button", { name: "Ouvrir" }));
    await vi.waitFor(() => expect(go).toHaveBeenCalledWith(ENTRY));
    expect(fetched).toHaveBeenCalledWith("/auth/machines/n1/open", expect.objectContaining({ method: "POST" }));
  });

  it.each([undefined, false, "unknown"])("keeps only Open when new chat support is %s", async (capability) => {
    const fetched = node(state);
    fetched.mockResolvedValueOnce(Response.json({ ...state, peers: [{ ...state.peers[0], can_start: capability }] }));
    const go = vi.fn();
    render(<Machines go={go} />);
    const button = await screen.findByRole("button", { name: "Ouvrir" });
    expect(screen.queryByRole("button", { name: /Nouvelle conversation/ })).toBeNull();
    await userEvent.click(button);
    await vi.waitFor(() => expect(go).toHaveBeenCalledWith(ENTRY));
  });

  it("chooses a machine before composing, without sending a draft or files", async () => {
    const fetched = node(state);
    const go = vi.fn();
    render(<Machines go={go} />);
    await userEvent.click(await screen.findByRole("button", { name: "Nouvelle conversation sur portable" }));
    await vi.waitFor(() => expect(go).toHaveBeenCalledWith(ENTRY));
    const posts = fetched.mock.calls.filter(([, init]) => init?.method === "POST");
    expect(posts).toHaveLength(1);
    expect(posts[0]![0]).toBe("/auth/machines/n1/new");
    expect(posts[0]![1]?.body).toBeUndefined();
  });

  it.each([
    ["unavailable", new Response(null, { status: 503 })],
    ["another machine", Response.json({ url: ENTRY.replace("n1.localhost", "n2.localhost") })],
    ["another page", Response.json({ url: ENTRY.replace("/auth/machines/enter", "/") })],
  ] as const)("stays on this node if the selected destination is %s", async (_, answer) => {
    const fetched = node(state);
    const go = vi.fn();
    render(<Machines go={go} />);
    const button = await screen.findByRole("button", { name: "Nouvelle conversation sur portable" });
    fetched.mockResolvedValueOnce(answer);
    await userEvent.click(button);
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(go).not.toHaveBeenCalled();
  });

  it.each(["leave", "disconnect", "downgrade"])("drops a pending choice on %s", async (event) => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const fetched = node(state);
    const go = vi.fn();
    const { unmount } = render(<Machines go={go} />);
    const button = await screen.findByRole("button", { name: "Nouvelle conversation sur portable" });
    let finish!: (response: Response) => void;
    const pending = new Promise<Response>((resolve) => { finish = resolve; });
    fetched.mockReturnValueOnce(pending);
    await userEvent.click(button);
    expect((screen.getByRole("button", { name: "Ouvrir" }) as HTMLButtonElement).disabled).toBe(true);
    const signal = fetched.mock.calls.at(-1)![1]?.signal;
    if (event === "leave") {
      unmount();
    } else {
      const peers = event === "disconnect" ? [] : [{ ...state.peers[0], can_start: false }];
      fetched.mockResolvedValueOnce(Response.json({ ...state, peers }));
      await act(() => vi.advanceTimersByTimeAsync(5_000));
      expect(screen.queryByRole("button", { name: /Nouvelle conversation/ })).toBeNull();
    }
    expect(signal?.aborted).toBe(true);
    finish(Response.json({ url: ENTRY }));
    await pending;
    expect(go).not.toHaveBeenCalled();
  });

  it("offers no destination on a node without paired machines", async () => {
    node({ ...state, peers: [] });
    render(<Machines />);
    expect(await screen.findByText("Aucune machine liée à ce nœud.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation/ })).toBeNull();
  });

  it("removes a machine after the owner confirms", async () => {
    const fetched = node(state);
    const confirmed = vi.fn(() => false);
    vi.stubGlobal("confirm", confirmed);
    render(<Machines />);
    const [first] = await screen.findAllByRole("button", { name: "Retirer" });
    await userEvent.click(first!);
    expect(fetched).not.toHaveBeenCalledWith("/auth/machines/n1/remove", { method: "POST" });
    confirmed.mockReturnValue(true);
    await userEvent.click(first!);
    expect(fetched).toHaveBeenCalledWith("/auth/machines/n1/remove", { method: "POST" });
  });

  it("says where a machine opens when it cannot from this page", async () => {
    node({ ...state, can_open: false });
    render(<Machines />);
    expect(await screen.findByRole("heading", { name: "portable" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Ouvrir" })).toBeNull();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation/ })).toBeNull();
    expect(screen.getByText(/à une adresse « localhost »/)).toBeTruthy();
  });

  it("frames a relayed machine with the way back", () => {
    document.cookie = "fronde_peer_name=mon%20portable";
    document.cookie = "fronde_peer_origin=http%3A%2F%2Flocalhost%3A8484";
    render(
      <PeerFrame>
        <p>page</p>
      </PeerFrame>,
    );
    expect(screen.getByText(/Tu es sur mon portable/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Revenir à ce nœud" }).getAttribute("href")).toBe(
      "http://localhost:8484/connections",
    );
    expect(screen.getByText("page")).toBeTruthy();
  });
});
