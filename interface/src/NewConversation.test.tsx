// The normal + route, before the first file could be uploaded to the wrong node.
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { navigate } from "./router";
import { FakeSocket } from "./test-socket";
import { FakeUpload } from "./test-upload";

const laptop = {
  id: "11111111-2222-3333-4444-555555555555", name: "portable", platform: "linux", connected: true,
  can_start: true, route: null, last_seen: null,
};
const list = (peers: unknown[] = [laptop], can_open: unknown = true) => Response.json({ peers, can_open, links: [] });
const entry = () => Response.json({
  url: `${location.protocol}//${laptop.id}.localhost${location.port ? ":" + location.port : ""}/auth/machines/enter?token=mock`,
});
const message = () => screen.getByRole("textbox", { name: "Message" });
const here = () => screen.getByRole("button", { name: "Ce nœud" });
const remote = () => screen.getByRole("button", { name: "Nouvelle conversation sur portable" });

async function open(path = "/new", no_sign_in = false) {
  history.pushState(null, "", path);
  render(<App />);
  const socket = FakeSocket.last();
  await act(async () => {
    socket.open();
    socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "tester", no_sign_in });
    await new Promise((resolve) => setTimeout(resolve, 25));
  });
  return socket;
}

function pending() {
  let resolve!: (value: Response) => void;
  const promise = new Promise<Response>(done => { resolve = done; });
  return { promise, resolve };
}

function serve() {
  const request = vi.fn(async (path: string, _init?: RequestInit) =>
    path === "/auth/machines" ? list() : new Response(null, { status: 503 }));
  vi.stubGlobal("fetch", request);
  return request;
}

describe("the destination of a new conversation", () => {
  beforeEach(() => {
    FakeSocket.install();
    FakeUpload.install();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("waits for discovery and the selected node before accepting paste, drop or a first message", async () => {
    const request = serve();
    const discovery = pending();
    request.mockReturnValueOnce(discovery.promise);
    const socket = await open("/");
    expect(request).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(location.pathname).toBe("/new");
    expect(screen.queryByRole("textbox")).toBeNull();
    await act(async () => discovery.resolve(list()));
    const file = new File(["demo"], "a.txt");
    const drop = { dataTransfer: { types: ["Files"], files: [file] } };
    expect(fireEvent.drop(here(), drop)).toBe(false);
    fireEvent.paste(remote(), { clipboardData: { files: [file] } });
    expect(FakeUpload.all).toHaveLength(0);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
    await userEvent.click(here());
    expect(screen.getByText("Conversation sur ce nœud.")).toBeTruthy();
    fireEvent.drop(message(), drop);
    expect(FakeUpload.all.map(file => file.url)).toEqual(["/ws/attachments?name=a.txt"]);
    await act(async () => { FakeUpload.all[0]!.keep("a1"); });
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    const create = socket.sent.at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect(create.attachments).toEqual(["a1"]);
    await act(async () => socket.receive({ type: "created", thread: 7, client_id: create.client_id }));
    expect(location.pathname).toBe("/t/7");
    expect(screen.getByText("Conversation sur ce nœud.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    expect(request).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(remote()).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("sends a bodyless request and never falls back to local after a refused handover", async () => {
    const request = serve();
    const socket = await open();
    const post = pending();
    request.mockResolvedValueOnce(list()).mockReturnValueOnce(post.promise);
    await userEvent.click(remote());
    expect(request.mock.calls[2]?.[0]).toBe("/auth/machines/11111111-2222-3333-4444-555555555555/new");
    expect(request.mock.calls[2]?.[1]).toMatchObject({ method: "POST", redirect: "error" });
    expect(request.mock.calls[2]?.[1]?.body).toBeUndefined();
    expect((here() as HTMLButtonElement).disabled).toBe(true);
    fireEvent.paste(here(), { clipboardData: { files: [new File(["demo"], "b.txt")] } });
    fireEvent.drop(remote(), { dataTransfer: { types: ["Files"], files: [new File(["demo"], "a.txt")] } });
    await act(async () => post.resolve(new Response(null, { status: 503 })));
    expect(screen.getByRole("alert").textContent).toContain("Impossible d’ouvrir cette machine");
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(FakeUpload.all).toHaveLength(0);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    expect(request).toHaveBeenCalledTimes(3);
    await userEvent.click(here());
    expect(message()).toBeTruthy();
  });

  it.each(["leave", "disconnect", "downgrade", "replacement", "failed list", "pagehide", "auth change", "simple"])(
    "withdraws a pending selection on %s, even if the answer arrives later",
    async (event) => {
      vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
      const request = serve();
      const socket = await open();
      const post = pending();
      request.mockResolvedValueOnce(list()).mockReturnValueOnce(post.promise);
      await userEvent.click(remote());
      const signal = request.mock.calls[2]?.[1]?.signal;
      if (event === "leave") {
        await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
      } else if (event === "pagehide") {
        act(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })));
      } else if (event === "auth change" || event === "simple") {
        await act(async () => {
          socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "tester", no_sign_in: event === "auth change", simple: event === "simple" });
          await new Promise((resolve) => setTimeout(resolve, 25));
        });
      } else if (event === "disconnect") {
        act(() => socket.drop(1006));
      } else {
        request.mockResolvedValueOnce(event === "failed list" ? new Response(null, { status: 503 }) :
          list([{ ...laptop, ...(event === "replacement" ? { name: "bureau" } : { can_start: false }) }]));
        await act(() => vi.advanceTimersByTimeAsync(5_000));
      }
      expect(signal?.aborted).toBe(true);
      await act(async () => post.resolve(entry()));
      expect(location.pathname).toBe(event === "leave" ? "/" : "/new");
      if (event !== "leave") expect(screen.queryByRole("textbox")).toBeNull();
      expect(screen.queryByRole("button", { name: "Nouvelle conversation sur portable" })).toBeNull();
      expect(FakeUpload.all).toHaveLength(0);
      expect(socket.sent.map(({ type }) => type)).toEqual(event === "auth change" || event === "simple" ? ["hello", "hello"] : ["hello"]);
    },
  );

  it("does not use a previous hello or a closing socket between redraws", async () => {
    const request = serve();
    const socket = await open();
    const button = remote();
    act(() => {
      socket.readyState = 2;
      fireEvent.click(button);
      socket.readyState = FakeSocket.OPEN;
      socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "other" });
      fireEvent.click(button);
    });
    expect(request).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("withdraws the POST on a new authenticated hello before the next redraw", async () => {
    const request = serve();
    const socket = await open();
    const post = pending();
    request.mockResolvedValueOnce(list()).mockReturnValueOnce(post.promise);
    await userEvent.click(remote());
    const signal = request.mock.calls[2]?.[1]?.signal;
    expect(signal?.aborted).toBe(false);
    act(() => socket.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "other" }));
    expect(signal?.aborted).toBe(true);
    await act(async () => post.resolve(entry()));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(request).toHaveBeenCalledTimes(3);
  });

  it.each(["before", "after"])("requires the same eligible peer %s a handover request", async phase => {
    const request = serve();
    await open();
    if (phase === "after") request.mockResolvedValueOnce(list()).mockResolvedValueOnce(entry());
    request.mockResolvedValueOnce(list([{ ...laptop, name: "bureau" }]));
    await userEvent.click(remote());
    expect(request.mock.calls.map(([path]) => path)).toEqual(phase === "before"
      ? ["/auth/machines", "/auth/machines"]
      : ["/auth/machines", "/auth/machines", `/auth/machines/${laptop.id}/new`, "/auth/machines"]);
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
  });

  it("does not accept an eventual entry if the socket closes during final verification", async () => {
    const request = serve();
    const socket = await open();
    const verify = pending();
    request.mockResolvedValueOnce(list()).mockResolvedValueOnce(entry()).mockReturnValueOnce(verify.promise);
    await userEvent.click(remote());
    expect(request).toHaveBeenCalledTimes(4);
    socket.readyState = 2;
    await act(async () => verify.resolve(list()));
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
  });

  it("does not turn a choice into a local editor after a simple restart and a later empty list", async () => {
    const request = serve();
    const socket = await open();
    const post = pending();
    request.mockResolvedValueOnce(list()).mockReturnValueOnce(post.promise);
    await userEvent.click(remote());
    const hello = { type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "tester" } as const;
    await act(async () => {
      socket.receive({ ...hello, simple: true });
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    expect(screen.getByText(/mode simple/)).toBeTruthy();
    request.mockResolvedValueOnce(list([]));
    await act(async () => {
      socket.receive(hello);
      post.resolve(entry());
      await new Promise(resolve => setTimeout(resolve, 25));
    });
    expect(location.pathname).toBe("/new");
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("alert")).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    await userEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(message()).toBeTruthy();
  });

  it.each([true, false])("opens a single-node composer after + during reconnect (no_sign_in=%s)", async no_sign_in => {
    const request = serve().mockResolvedValueOnce(list([]));
    const socket = await open("/", no_sign_in);
    vi.useFakeTimers();
    act(() => { socket.drop(1006); vi.advanceTimersByTime(1_000); });
    const next = FakeSocket.last();
    act(() => next.open());
    fireEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(location.pathname).toBe("/new");
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(request).not.toHaveBeenCalled();
    await act(async () => {
      next.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "tester", no_sign_in });
      await vi.advanceTimersByTimeAsync(25);
    });
    expect(message()).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Ce nœud|Nouvelle conversation sur/ })).toBeNull();
    expect(request.mock.calls.map(([path]) => path)).toEqual(no_sign_in ? [] : ["/auth/machines"]);
    expect(next.sent.map(m => m.type)).toEqual(["hello"]);
  });

  it("does not unlock local composition when an unsigned reconnect revoked a peer selection", async () => {
    const request = serve();
    const socket = await open();
    const post = pending();
    request.mockResolvedValueOnce(list()).mockReturnValueOnce(post.promise);
    await userEvent.click(remote());
    vi.useFakeTimers();
    act(() => { socket.drop(1006); vi.advanceTimersByTime(1_000); });
    const next = FakeSocket.last();
    await act(async () => {
      next.open();
      next.receive({ type: "hello", thread: 1, log_id: "main", last_seq: 0, user: "tester", no_sign_in: true });
      await vi.advanceTimersByTimeAsync(25);
      post.resolve(entry());
    });
    expect(location.pathname).toBe("/new");
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(request).toHaveBeenCalledTimes(3);
    expect(next.sent.map(m => m.type)).toEqual(["hello"]);
  });

  it("does not restore choices from a hidden page by polling", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const request = serve();
    await open();
    act(() => window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true })));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(request).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    await act(async () => window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
    expect(request).toHaveBeenCalledTimes(2);
    expect(remote()).toBeTruthy();
  });

  it.each([
    ["HTTP 503", () => new Response(null, { status: 503 })],
    ["an interrupted request", () => Promise.reject(new TypeError("fetch failed"))],
    ["an unreadable response", () => new Response("not JSON")],
    ["an invalid response shape", () => Response.json({ peers: [] })],
    ["an invalid permission flag", () => list([laptop], "yes")],
    ["a missing peer", () => list([null])],
    ["an invalid peer ID", () => list([{ ...laptop, id: "another-name" }])],
    ["an invalid connection state", () => list([{ ...laptop, connected: "true" }])],
    ["an invalid start capability", () => list([{ ...laptop, can_start: "true" }])],
    ["an ambiguous peer ID", () => list([laptop, { ...laptop, name: "other" }])],
  ] as const)("requires an explicit local choice when discovery has %s", async (_, answer) => {
    const request = serve().mockImplementationOnce(async () => answer());
    const socket = await open();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("Impossible de charger les machines");
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    const file = new File(["demo"], "not-yet.txt");
    fireEvent.paste(here(), { clipboardData: { files: [file] } });
    expect(fireEvent.drop(here(), { dataTransfer: { types: ["Files"], files: [file] } })).toBe(false);
    expect(FakeUpload.all).toHaveLength(0);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);

    await userEvent.click(here());
    expect(screen.getByText("Conversation sur ce nœud.")).toBeTruthy();
    fireEvent.drop(message(), { dataTransfer: { types: ["Files"], files: [file] } });
    expect(FakeUpload.all.map(file => file.url)).toEqual(["/ws/attachments?name=not-yet.txt"]);
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
  });

  it("waits for a specific machine after the first discovery request recovers", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const desk = { ...laptop, id: "77777777-7777-7777-7777-777777777777", name: "bureau" };
    const request = serve().mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockImplementation(async path => path === "/auth/machines" ? list([laptop, desk]) :
        new Response(null, { status: 503 }));
    const socket = await open();
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(remote()).toBeTruthy();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines", "/auth/machines"]);

    await userEvent.click(screen.getByRole("button", { name: "Nouvelle conversation sur bureau" }));
    expect(request.mock.calls.filter(([, init]) => init?.method === "POST").map(([path]) => path))
      .toEqual(["/auth/machines/77777777-7777-7777-7777-777777777777/new"]);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(FakeUpload.all).toHaveLength(0);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it("does not choose the local node on an empty retry after failed discovery", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const request = serve().mockResolvedValueOnce(new Response(null, { status: 503 }))
      .mockResolvedValueOnce(list([]));
    const socket = await open();
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByRole("alert").textContent).toContain("Aucune autre machine disponible");
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines", "/auth/machines"]);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);

    await userEvent.click(here());
    expect(message()).toBeTruthy();
    expect(screen.getByText("Conversation sur ce nœud.")).toBeTruthy();
    expect(FakeUpload.all).toHaveLength(0);
  });

  it.each([
    ["no pairs", list([])],
    ["no permission", list([laptop], false)],
    ["offline", list([{ ...laptop, connected: false }])],
    ["a legacy peer without start capability", list([{ ...laptop, can_start: undefined }])],
    ["a legacy node without machine discovery (HTTP 404)", new Response(null, { status: 404 })],
  ] as const)("has no picker for %s", async (_, answer) => {
    const request = serve();
    request.mockResolvedValueOnce(answer);
    await open();
    expect(message()).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur|Ce nœud/ })).toBeNull();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
  });

  it.each([["/new?from=machines", false], ["/new", true]] as const)(
    "never looks for another destination on %s with no_sign_in=%s", async (path, noSignIn) => {
      const request = serve();
      await open(path, noSignIn);
      expect(message()).toBeTruthy();
      expect(request).not.toHaveBeenCalled();
    },
  );

  it("separates equal peer names and does not leave focus on a renamed destination", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const request = serve();
    const id = "77777777-7777-7777-7777-777777777777";
    request.mockResolvedValueOnce(list([laptop, { ...laptop, id }]));
    await open();
    const first = screen.getByRole("button", { name: /portable · 11111111/ });
    expect(screen.getByRole("button", { name: /portable · 77777777/ })).toBeTruthy();
    first.focus();
    request.mockResolvedValueOnce(list([{ ...laptop, name: "bureau" }]));
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(document.activeElement).not.toBe(screen.getByRole("button", { name: /bureau/ }));
    await userEvent.keyboard("{Enter}");
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines", "/auth/machines"]);
  });

  it.each([
    ["fr", "Atelier photo", "Atelier  photo"],
    ["en", "Café", "Cafe\u0301"],
  ])("separates names that look the same and opens only the chosen ID (%s)", async (lang, firstName, secondName) => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue([lang]);
    const first = { ...laptop, name: firstName };
    const second = { ...laptop, id: "77777777-7777-7777-7777-777777777777", name: secondName };
    // A real machine can also have the literal name printed for a disambiguated choice.
    const third = { ...laptop, id: "88888888-8888-8888-8888-888888888888", name: `${firstName} · ${first.id}` };
    const peers = [first, second, third];
    const request = serve().mockImplementation(async path => path === "/auth/machines" ? list(peers) :
      new Response(null, { status: 503 }));
    const socket = await open();
    const names = screen.getAllByRole("button").map(button => button.textContent);
    for (const peer of peers) expect(names).toContain(`${peer.name} · ${peer.id}`);
    const pick = screen.getByRole("button", { name: new RegExp(second.id + "$") });
    pick.focus();
    await userEvent.keyboard("{Enter}");
    const posts = request.mock.calls.filter(([, init]) => init?.method === "POST");
    expect(posts.map(([path]) => path)).toEqual([`/auth/machines/${second.id}/new`]);
    expect(posts[0]?.[1]?.body).toBeUndefined();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(FakeUpload.all).toHaveLength(0);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it.each([
    ["fr", "Ce nœud", "Ce  nœud"],
    ["en", "This node", "This\u00a0node"],
  ])("distinguishes the local choice from a similar machine name (%s)", async (lang, local, other) => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue([lang]);
    const namedLikeHere = { ...laptop, name: other };
    const studio = { ...laptop, id: "77777777-7777-7777-7777-777777777777", name: "Studio" };
    const request = serve().mockResolvedValueOnce(list([namedLikeHere, studio]));
    const socket = await open();
    expect(screen.getByRole("button", { name: new RegExp(laptop.id + "$") }).textContent).toBe(`${other} · ${laptop.id}`);
    expect(screen.getByRole("button", { name: /Studio$/ }).textContent).toBe("Studio");
    await userEvent.click(screen.getByRole("button", { name: local }));
    await userEvent.type(message(), "local draft");
    expect(screen.getByDisplayValue("local draft")).toBeTruthy();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
    expect(FakeUpload.all).toHaveLength(0);
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it("does not accept an equivalent spelling as the selected machine's original name", async () => {
    const desk = { ...laptop, name: "Bureau café" };
    const other = { ...laptop, id: "77777777-7777-7777-7777-777777777777", name: "Bureau cafe\u0301" };
    const request = serve().mockResolvedValueOnce(list([desk, other]))
      .mockResolvedValueOnce(list([{ ...desk, name: other.name }, other]));
    const socket = await open();
    await userEvent.click(screen.getByRole("button", { name: new RegExp(desk.id + "$") }));
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines", "/auth/machines"]);
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
  });

  it("keeps keyboard focus on the same machine when a neighbour adds or removes its ID label", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const desk = { ...laptop, name: "Bureau café" };
    const other = { ...laptop, id: "77777777-7777-7777-7777-777777777777", name: "Bureau cafe\u0301" };
    let peers = [desk];
    const request = serve().mockImplementation(async path => path === "/auth/machines" ? list(peers) :
      new Response(null, { status: 503 }));
    await open();
    const short = () => screen.getByRole("button", { name: "Nouvelle conversation sur Bureau café" });
    short().focus();
    peers = [other, desk];
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: new RegExp(desk.id + "$") }));
    peers = [desk];
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(document.activeElement).toBe(short());
    expect(request.mock.calls.every(([path]) => path === "/auth/machines")).toBe(true);
    await userEvent.keyboard("{Enter}");
    expect(request.mock.calls.filter(([, init]) => init?.method === "POST").map(([path]) => path))
      .toEqual([`/auth/machines/${desk.id}/new`]);
  });

  it("keeps the focused peer, not the local button, when the interface language changes its label", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["fr"]);
    const desk = { ...laptop, name: "This  node" };
    const request = serve().mockResolvedValueOnce(list([desk]));
    await open();
    screen.getByRole("button", { name: /Nouvelle conversation sur This\s+node/ }).focus();
    languages.mockReturnValue(["en"]);
    act(() => window.dispatchEvent(new Event("languagechange")));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: new RegExp(desk.id + "$") }));
    expect(screen.getByRole("button", { name: "This node" })).not.toBe(document.activeElement);
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
  });

  it("does not leave a pending upload in another chat by opening a machine in its tab", async () => {
    const request = serve();
    await open("/");
    fireEvent.drop(message(), { dataTransfer: { types: ["Files"], files: [new File(["demo"], "other.txt")] } });
    await userEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(screen.getByText(/brouillon/)).toBeTruthy();
    expect(screen.queryByRole("link", { name: /nouvel onglet/ })).toBeNull();
    expect(document.querySelector('a[href="/connections"]')).toBeNull();
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    expect(screen.getByText("other.txt")).toBeTruthy();
    expect(FakeUpload.all[0]?.aborted).toBe(false);
    expect(request).toHaveBeenCalledTimes(1);
  });

  it("does not revive a refused machine from a refresh started before the refusal", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const request = serve();
    await open();
    const stale = pending();
    request.mockReturnValueOnce(stale.promise);
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    await userEvent.click(remote());
    expect(screen.getByRole("alert")).toBeTruthy();
    await act(async () => stale.resolve(list()));
    expect(screen.queryByRole("button", { name: /Nouvelle conversation sur/ })).toBeNull();
    expect(screen.queryByRole("textbox")).toBeNull();
    await act(() => vi.advanceTimersByTimeAsync(5_000));
    expect(remote()).toBeTruthy();
    expect(request.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(1);
  });

  it("keeps a local new draft on return, even if a machine is now available", async () => {
    const request = serve();
    request.mockResolvedValueOnce(list([]));
    await open();
    await userEvent.type(message(), "local");
    fireEvent.drop(message(), { dataTransfer: { types: ["Files"], files: [new File(["demo"], "draft.txt")] } });
    await act(async () => navigate({ view: "list" }));
    await userEvent.click(screen.getByRole("link", { name: "Nouvelle conversation" }));
    expect(screen.getByDisplayValue("local")).toBeTruthy();
    expect(screen.getByText("draft.txt")).toBeTruthy();
    expect(request).toHaveBeenCalledTimes(1);
    expect(FakeUpload.all).toHaveLength(1);
    expect(FakeUpload.all[0]?.aborted).toBe(false);
  });

  it("does not offer an unguarded handover when another conversation has a draft", async () => {
    vi.spyOn(navigator, "languages", "get").mockReturnValue(["en"]);
    const request = serve();
    await open("/");
    await userEvent.type(message(), "other text");
    await userEvent.click(screen.getByRole("link", { name: "New conversation" }));
    expect(screen.getByText(/draft/)).toBeTruthy();
    expect(screen.queryByRole("link", { name: /another tab/ })).toBeNull();
    expect(document.querySelector('a[href="/connections"]')).toBeNull();
    expect(screen.queryByRole("button", { name: /New conversation on/ })).toBeNull();
    await userEvent.click(screen.getByRole("link", { name: "Back to conversation" }));
    expect(screen.getByDisplayValue("other text")).toBeTruthy();
    expect(request.mock.calls.map(([path]) => path)).toEqual(["/auth/machines"]);
  });
});
