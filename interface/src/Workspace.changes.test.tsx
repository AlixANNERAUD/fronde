import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg } from "./protocol/generated";
import { navigate } from "./router";
import { ended, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";
import { FakeUpload } from "./test-upload";

const base = "/ws/files/2/changes";
const log = "6a4d5ae78ae842a69d6208fe21071ab1";
const otherLog = "8f18df3b364b47a3a19e073fa76cc187";
const review = (seq?: number, id = log) => base + (seq === undefined ? "" : "/" + seq) + "?log_id=" + id;
const file = {
  path: "src/lib.rs",
  change: "modified",
  patch: "@@ -7,2 +7,2 @@\n let keep = 0;\n-gone\n+<script>new()</script>\n",
  additions: 1,
  deletions: 1,
};
const latest = { seq: 4, files: 1, additions: 1, deletions: 1, partial: true };
const earlier = { seq: 1, files: 0, additions: 0, deletions: 0, partial: false };
const listing = { project: true, turns: [latest, earlier] };

async function open(get: (path: string) => Promise<Response>) {
  vi.stubGlobal("fetch", (path: string) => {
    if (path === "/ws/files/2?path=") {
      return Promise.resolve(Response.json({ root: "/agent", entries: [], truncated: false }));
    }
    return get(path);
  });
  history.pushState(null, "", "/t/2");
  render(<App />);
  await act(async () => {
    const socket = FakeSocket.last();
    socket.open();
    socket.receive({ type: "hello", log_id: log, last_seq: 6, thread: 2, simple: false });
    for (const message of [user(1, "Commence"), ended(3), user(4, "Change"), ended(6)]) socket.receive(message);
  });
  await userEvent.click(screen.getByRole("button", { name: /^(Fichiers|Files)$/ }));
  await userEvent.click(screen.getByRole("tab", { name: /^(Modifications|Changes)$/ }));
}

const get = async (path: string) => {
  if (path === review()) return Response.json(listing);
  if (path === review(4)) return Response.json({ ...latest, files: [file] });
  if (path === review(1)) return Response.json({ ...earlier, files: [] });
  throw Error(path);
};

const quoteLine = () => userEvent.click(screen.getByRole("button", { name: "Commenter la ligne ajoutée 8 de src/lib.rs" }));
const staged = () => screen.queryByRole("list", { name: "Citations à envoyer" });
const submit = () => userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
const outgoing = (socket: FakeSocket) => socket.sent.filter((message) => message.type === "send");

async function chooseModel() {
  await act(async () => FakeSocket.last().receive({
    type: "threads",
    threads: [summary(2, "Projet", "10:00", { model: "small", can_choose_model: true })],
    providers: [{
      id: "claude",
      name: "Claude",
      models: [{ id: "small", name: "Small" }, { id: "large", name: "Large" }],
    }],
  }));
  await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Modèle" }), "large");
}

async function reopenSocket() {
  const prior = FakeSocket.last();
  const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  try {
    await act(async () => {
      prior.drop(1006);
      document.dispatchEvent(new Event("visibilitychange"));
    });
  } finally {
    visibility.mockRestore();
  }
  const socket = FakeSocket.last();
  expect(socket).not.toBe(prior);
  await act(async () => socket.open());
  return socket;
}

function greet(socket: FakeSocket, id: string, last = 6) {
  return act(async () => socket.receive({ type: "hello", log_id: id, last_seq: last, thread: 2, simple: false }));
}

const changes = () => screen.getByRole("tab", { name: "Modifications", selected: true });
const waiting = () => within(screen.getByRole("tabpanel", { name: /^(Modifications|Changes)$/ })).getByRole("status");

async function inspectEarlier() {
  await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Tour" }), "1");
  await screen.findByText(/Aucune modification de texte/);
}

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

describe("changes in a project checkout", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => {
    localStorage.removeItem("fronde.ui.language");
    vi.unstubAllGlobals();
  });

  it("shows a turn as text, warns of omissions, and lets the owner read a previous turn", async () => {
    await open(get);
    const panel = screen.getByRole("tabpanel");
    expect(await within(panel).findByText("src/lib.rs")).toBeTruthy();
    expect(panel.textContent).toContain("<script>new()</script>");
    expect(within(panel).getByRole("option", { name: /#4.*Change/ })).toBeTruthy();
    expect(panel.querySelector("script")).toBeNull();
    expect(panel.textContent).toMatch(/incomplète/i);
    await userEvent.selectOptions(within(panel).getByRole("combobox", { name: "Tour" }), "1");
    expect(await within(panel).findByText(/Aucune modification de texte/)).toBeTruthy();
    expect(panel.textContent).not.toContain("src/lib.rs");
  });

  it("quotes the selected side and line for review without sending anything", async () => {
    await open(get);
    await userEvent.click(await screen.findByRole("button", { name: "Commenter la ligne ajoutée 8 de src/lib.rs" }));
    const quotes = screen.getByRole("list", { name: "Citations à envoyer" });
    expect(quotes.textContent).toContain("checkout/src/lib.rs:8");
    expect(quotes.textContent).toContain("tour #4");
    expect(quotes.textContent).toContain("+<script>new()</script>");
    expect(screen.getByRole("textbox", { name: "Commentaire sur la citation 1" })).toBe(document.activeElement);
    expect(FakeSocket.last().sent.filter(({ type }) => type === "send")).toEqual([]);
  });

  it("distinguishes no project from no changes and retries a failed request", async () => {
    let count = 0;
    await open(async () => ++count === 1 ? new Response(null, { status: 503 }) : Response.json({ project: false, turns: [] }));
    expect(await screen.findByRole("alert")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Actualiser" }));
    expect(await screen.findByText(/Aucun projet Git/)).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Tour" })).toBeNull();
  });

  it.each([
    [200, { turns: [] }],
    [202, { project: true, turns: [] }],
    [206, { project: false, turns: [] }],
  ])("does not take an incomplete list for an empty history (%i, %j)", async (status, body) => {
    const load = vi.fn(get);
    await open(load);
    await inspectEarlier();
    const refresh = screen.getByRole("button", { name: "Actualiser" });
    load.mockClear();
    load.mockResolvedValueOnce(Response.json(body, { status }));
    await userEvent.click(refresh);
    expect((await screen.findByRole("alert")).textContent).toMatch(/Impossible de lire/);
    expect(screen.queryByText(/Aucun (projet|tour)/)).toBeNull();
    expect(load.mock.calls).toEqual([[review()]]);
    await userEvent.click(refresh);
    await screen.findByText(/Aucune modification de texte/);
    expect(load.mock.calls).toEqual([[review()], [review()], [review(1)]]);
  });

  it.each([
    [200, { seq: 1, partial: true, files: [file] }],
    [200, { seq: 4, files: [] }],
    [200, { seq: 4, partial: true, files: [] }],
    [206, { seq: 4, partial: true, files: [file] }],
    [200, { seq: 4, partial: true, files: [{ ...file, patch: file.patch.replace(" let keep = 0;\n", "") }] }],
    [200, { seq: 4, partial: true, files: [{ ...file, patch: "-gone\n+new\n" }] }],
  ])("does not show or quote an unconfirmed turn (%i, %j)", async (status, body) => {
    const load = vi.fn(async (path: string) => path === review(4) ? Response.json(body, { status }) : get(path));
    await open(load);
    expect((await screen.findByRole("alert")).textContent).toMatch(/tour n’est pas disponible/);
    expect(screen.queryByText(/Aucune modification de texte/)).toBeNull();
    expect(screen.queryByText(file.path)).toBeNull();
    expect(screen.queryByRole("button", { name: /Commenter la ligne/ })).toBeNull();
    expect(load.mock.calls).toEqual([[review()], [review(4)]]);
    load.mockImplementation(get);
    await userEvent.click(screen.getByRole("button", { name: "Actualiser" }));
    expect(await screen.findByText(file.path)).toBeTruthy();
  });

  it("lets a reader inspect archived changes without offering a comment", async () => {
    await open(get);
    await act(async () => FakeSocket.last().receive({
      type: "threads",
      threads: [summary(2, "Projet", "10:00", { archived: true })],
    }));
    expect(await screen.findByText("src/lib.rs")).toBeTruthy();
    expect(await screen.findByText(/Conversation archivée/)).toBeTruthy();
    expect(screen.queryAllByRole("button", { name: /Commenter la ligne/ })).toHaveLength(0);
  });

  it("requests a new list only when the running turn ends", async () => {
    const fetch = vi.fn(get);
    await open(fetch);
    expect(await screen.findByText("src/lib.rs")).toBeTruthy();
    const before = fetch.mock.calls.filter(([path]) => path === review()).length;
    await act(async () => FakeSocket.last().receive(user(7, "Encore")));
    expect(fetch.mock.calls.filter(([path]) => path === review())).toHaveLength(before);
    await act(async () => FakeSocket.last().receive(ended(8)));
    await waitFor(() => expect(fetch.mock.calls.filter(([path]) => path === review())).toHaveLength(before + 1));
  });

  it("distinguishes missing authentication from a broken connection", async () => {
    await open(async () => new Response(null, { status: 401 }));
    expect((await screen.findByRole("alert")).textContent).toMatch(/connexion du propriétaire/);
  });

  it("does not display or quote a review refused for a different log", async () => {
    const fetch = vi.fn(async (path: string) => path === review(4) ? new Response(null, { status: 404 }) : get(path));
    await open(fetch);
    expect((await screen.findByRole("alert")).textContent).toMatch(/tour n’est pas disponible/);
    expect(fetch).toHaveBeenCalledWith(review());
    expect(fetch).toHaveBeenCalledWith(review(4));
    expect(screen.queryByText("src/lib.rs")).toBeNull();
    expect(screen.queryByRole("button", { name: /Commenter la ligne/ })).toBeNull();
    expect(screen.queryByRole("list", { name: "Citations à envoyer" })).toBeNull();
  });

  it.each([false, true])("reloads the picked turn after the same log reconnects (retry: %s)", async (retry) => {
    const load = vi.fn(get);
    await open(load);
    await inspectEarlier();
    load.mockClear();
    const socket = await reopenSocket();
    expect(screen.queryByRole("combobox", { name: "Tour" })).toBeNull();
    expect(screen.queryByText(/Aucune modification de texte/)).toBeNull();
    expect(load).not.toHaveBeenCalled();
    if (retry) load.mockResolvedValueOnce(new Response(null, { status: 503 }));
    await greet(socket, log);
    await receive({ type: "threads", threads: [summary(2, "Projet")] });
    if (retry) {
      await screen.findByRole("alert");
      expect(load.mock.calls).toEqual([[review()]]);
      load.mockClear();
      await userEvent.click(screen.getByRole("button", { name: "Actualiser" }));
    }
    expect((await screen.findByRole("combobox", { name: "Tour" }) as HTMLSelectElement).value).toBe("1");
    await screen.findByText(/Aucune modification de texte/);
    expect(load.mock.calls).toEqual([[review()], [review(1)]]);
  });

  it.each([false, true])("follows a new turn only without a choice (picked: %s)", async (picked) => {
    const load = vi.fn(get);
    await open(load);
    await screen.findByText(file.path);
    if (picked) await inspectEarlier();
    load.mockClear();
    load.mockImplementation(async (path) => {
      if (path === review()) return Response.json({ project: true, turns: [{ ...latest, seq: 7 }, ...listing.turns] });
      if (path === review(7)) return Response.json({ ...latest, seq: 7, files: [file] });
      return get(path);
    });
    await receive(user(7, "Encore"), ended(8));
    await waitFor(() => expect(load.mock.calls).toEqual([[review()], [review(picked ? 1 : 7)]]));
  });

  it("forgets a missing choice even if a later refresh offers that number again", async () => {
    const load = vi.fn(get);
    await open(load);
    await inspectEarlier();
    load.mockResolvedValueOnce(Response.json({ project: true, turns: [latest] }));
    const refresh = screen.getByRole("button", { name: "Actualiser" });
    await userEvent.click(refresh);
    await screen.findByText(file.path);
    load.mockClear();
    await userEvent.click(refresh);
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    expect(load.mock.calls).toEqual([[review()], [review(4)]]);
  });

  it.each(["thread", "log"])("does not carry a picked number into a different %s", async (change) => {
    const load = vi.fn(async (path: string) => get(path.replace("/3/changes", "/2/changes").replace(otherLog, log)));
    await open(load);
    await inspectEarlier();
    const thread = change === "thread" ? 3 : 2;
    if (thread === 3) act(() => navigate({ view: "thread", id: 3 }));
    else await reopenSocket();
    await receive(
      { type: "hello", thread, log_id: thread === 3 ? log : otherLog, last_seq: 6 },
      user(1, "Autre"), ended(3), user(4, "Suite"), ended(6),
    );
    await screen.findByText(file.path);
    expect((screen.getByRole("combobox", { name: "Tour" }) as HTMLSelectElement).value).toBe("4");
  });

  it("keeps Changes and the draft through a reconnect but waits for the last replayed entry", async () => {
    const load = vi.fn(get);
    await open(load);
    await screen.findByText(file.path);
    const tab = changes();
    const box = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box, "À conserver.");
    load.mockClear();
    const socket = await reopenSocket();
    expect(changes()).toBe(tab);
    expect(screen.queryByText(file.path)).toBeNull();
    expect(waiting().textContent).toMatch(/synchronisation/);
    await greet(socket, log, 8);
    await receive(user(7, "Reprise"));
    expect(load).not.toHaveBeenCalled();
    expect(screen.queryByRole("combobox", { name: "Tour" })).toBeNull();
    expect(waiting().textContent).toMatch(/synchronisation/);
    await receive(ended(8));
    await screen.findByText(file.path);
    expect(load.mock.calls).toEqual([[review()], [review(4)]]);
    expect(changes()).toBe(tab);
    expect(box.value).toBe("À conserver.");
    expect(document.activeElement).toBe(box);
  });

  it("keeps the tab on a new and a cached thread, without loading Files or showing a late diff", async () => {
    let finish!: (response: Response) => void;
    const late = new Promise<Response>((resolve) => { finish = resolve; });
    const third = "/ws/files/3/changes?log_id=" + otherLog;
    let first = true;
    const load = vi.fn(async (path: string) => {
      if (path === third) return Response.json({ project: false, turns: [] });
      if (path !== review(4)) return get(path);
      if (!first) return Response.json({ ...latest, files: [{ ...file, path: "fresh.rs" }] });
      first = false;
      return late;
    });
    await open(load);
    await waitFor(() => expect(load).toHaveBeenCalledWith(review(4)));
    load.mockClear();
    act(() => navigate({ view: "thread", id: 3 }));
    const tab = changes();
    expect(document.activeElement).toBe(tab);
    expect(waiting().textContent).toMatch(/synchronisation/);
    // A relay can authorize a review without the node itself requiring a password.
    await receive({ type: "hello", thread: 3, log_id: otherLog, last_seq: 2, no_sign_in: true }, user(1, "Suite"));
    expect(load).not.toHaveBeenCalled();
    await receive(ended(2));
    await screen.findByText(/Aucun projet Git/);
    expect(load.mock.calls).toEqual([[third]]);
    expect(document.activeElement).toBe(tab);
    load.mockClear();
    act(() => navigate({ view: "thread", id: 2 }));
    expect(waiting().textContent).toMatch(/synchronisation/);
    expect(load).not.toHaveBeenCalled();
    await greet(FakeSocket.last(), log);
    await screen.findByText("fresh.rs");
    expect(load.mock.calls).toEqual([[review()], [review(4)]]);
    await act(async () => finish(Response.json({ ...latest, files: [file] })));
    expect(screen.queryByText(file.path)).toBeNull();
    expect(screen.getByText("fresh.rs")).toBeTruthy();
  });

  it("keeps focus in the panel when a diff disappears and never preloads an inactive or closed review", async () => {
    localStorage.setItem("fronde.ui.language", "en");
    const load = vi.fn(get);
    await open(load);
    await screen.findByText(file.path);
    const panel = screen.getByRole("tabpanel");
    screen.getByRole("combobox", { name: "Tour" }).focus();
    load.mockClear();
    await reopenSocket();
    expect(waiting().textContent).toMatch(/Waiting for the conversation/);
    expect(document.activeElement).toBe(panel);
    await userEvent.click(screen.getByRole("tab", { name: "Files" }));
    await receive({ type: "hello", thread: 2, log_id: log, last_seq: 6 });
    expect(load).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("tab", { name: "Changes" }));
    await screen.findByText(file.path);
    await reopenSocket();
    load.mockClear();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Files" }));
    await receive({ type: "hello", thread: 2, log_id: log, last_seq: 6 });
    expect(load).not.toHaveBeenCalled();
  });

  it("does not start a turn read from a late list, or fall back to Files for an empty log", async () => {
    let finish!: (response: Response) => void;
    const pending = new Promise<Response>((resolve) => { finish = resolve; });
    const load = vi.fn(async (path: string) => path === review() ? pending : get(path));
    await open(load);
    await waitFor(() => expect(load).toHaveBeenCalledWith(review()));
    const socket = FakeSocket.last();
    await act(async () => {
      socket.readyState = FakeSocket.CLOSED;
      finish(Response.json(listing));
    });
    expect(load.mock.calls).toEqual([[review()]]);
    expect(screen.queryByRole("combobox", { name: "Tour" })).toBeNull();
    await reopenSocket();
    await receive({ type: "hello", thread: 2, log_id: "", last_seq: 0 });
    expect(changes()).toBeTruthy();
    expect(waiting().textContent).toMatch(/indisponible/);
    expect(load.mock.calls).toEqual([[review()]]);
  });

  it.each(["refresh", "select"])("keeps focus and blocks %s before the new hello is drawn", async (action) => {
    const load = vi.fn(get);
    await open(load);
    await screen.findByText(file.path);
    const panel = screen.getByRole("tabpanel");
    const control = action === "refresh"
      ? screen.getByRole("button", { name: "Actualiser" })
      : screen.getByRole("combobox", { name: "Tour" });
    control.focus();
    load.mockClear();
    act(() => {
      FakeSocket.last().receive({ type: "hello", thread: 2, log_id: otherLog, last_seq: 1 });
      if (action === "refresh") fireEvent.click(control);
      else fireEvent.change(control, { target: { value: "1" } });
    });
    await within(panel).findByText(/synchronisation/);
    expect(load).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(panel);
  });

  it("drops the last server's review when the socket reports a different log for the same thread", async () => {
    const fetch = vi.fn(async (path: string) => path === review(undefined, otherLog)
      ? new Response(null, { status: 404 })
      : get(path));
    await open(fetch);
    expect(await screen.findByText("src/lib.rs")).toBeTruthy();
    await receive({ type: "hello", log_id: otherLog, last_seq: 6, thread: 2, simple: false });
    expect(screen.queryByText(file.path)).toBeNull();
    expect(fetch).not.toHaveBeenCalledWith(review(undefined, otherLog));
    // The unsolicited hello prompts a resync. Only its reply and replay authorize a read.
    await greet(FakeSocket.last(), otherLog);
    await receive(user(1, "Commence"), ended(3), user(4, "Change"), ended(6));
    expect((await screen.findByRole("alert")).textContent).toMatch(/Impossible de lire/);
    expect(fetch).toHaveBeenCalledWith(review(undefined, otherLog));
    expect(screen.queryByText("src/lib.rs")).toBeNull();
    expect(screen.queryByRole("button", { name: /Commenter la ligne/ })).toBeNull();
  });

  it("cannot send a staged diff before the current socket's hello", async () => {
    await open(get);
    await screen.findByText("src/lib.rs");
    await quoteLine();
    await userEvent.type(screen.getByRole("textbox", { name: "Commentaire sur la citation 1" }), "À relire.");
    const socket = await reopenSocket();
    await submit();
    expect(outgoing(socket)).toEqual([]);
    expect(staged()?.textContent).toContain("checkout/src/lib.rs:8");
    await greet(socket, log, 8);
    await submit();
    expect(outgoing(socket)).toEqual([]);
    expect(staged()?.textContent).toContain("checkout/src/lib.rs:8");
    await act(async () => {
      socket.receive(user(7, "Travail pendant la reconnexion."));
      socket.receive(ended(8));
    });
    await waitFor(() => expect((screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement).disabled).toBe(false));
    await submit();
    expect(outgoing(socket)).toHaveLength(1);
    expect(outgoing(socket)[0]?.text).toContain("checkout/src/lib.rs:8");
    expect(outgoing(socket)[0]?.text).toContain("À relire.");
    expect(outgoing(socket)[0]?.text).not.toContain(log);
  });

  it("gates a chosen model on the review replay and keeps its quoted draft on a stale receipt", async () => {
    await open(get);
    await screen.findByText("src/lib.rs");
    await quoteLine();
    await chooseModel();
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box(), "Relis ceci.");
    const socket = await reopenSocket();
    await submit();
    await greet(socket, log, 8);
    await submit();
    expect(socket.sent.map(({ type }) => type)).toEqual(["hello"]);
    await act(async () => {
      socket.receive(user(7, "Travail pendant la reconnexion."));
      socket.receive(ended(8));
    });
    await waitFor(() => expect((screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement).disabled).toBe(false));
    await submit();
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    expect(sent).toMatchObject({ provider: "claude", model: "large", thread: 2 });
    expect(sent.text).toContain("checkout/src/lib.rs:8");
    expect(sent.text).toContain("Relis ceci.");
    expect(sent.text).not.toContain(log);
    await act(async () => socket.receive({
      type: "sent_on_model", client_id: sent.client_id, thread: 2, log_id: log, seq: 8,
    }));
    expect(await screen.findByText(/Envoi non confirmé/)).toBeTruthy();
    expect(box().value).toBe("Relis ceci.");
    expect(staged()?.textContent).toContain("checkout/src/lib.rs:8");
    expect((screen.getByRole("combobox", { name: "Modèle" }) as HTMLSelectElement).value).toBe("large");
  });

  it("does not add new review notes to a draft waiting for a model receipt", async () => {
    await open(get);
    await screen.findByText("src/lib.rs");
    await chooseModel();
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Relis ceci.{Enter}");
    await screen.findByText("Envoi du message…");
    expect(screen.queryByText(file.path)).toBeNull();
    expect(screen.queryAllByRole("button", { name: /Commenter la ligne/ })).toHaveLength(0);
    const socket = FakeSocket.last();
    const sent = socket.sent.at(-1);
    if (sent?.type !== "send_on_model") throw new Error("no model send");
    await act(async () => socket.receive({
      type: "thread_refused", client_id: sent.client_id, thread: 2, reason: "Occupé.",
    }));
    await screen.findByRole("button", { name: "Commenter la ligne ajoutée 8 de src/lib.rs" });
  });

  it("removes a foreign staged diff after a reconnect, but keeps the typed draft", async () => {
    const secondFile = { ...file, path: "src/other.rs" };
    await open(async (path) => {
      if (path === review(undefined, otherLog)) return Response.json(listing);
      if (path === review(4, otherLog)) return Response.json({ ...latest, files: [secondFile] });
      return get(path);
    });
    await screen.findByText("src/lib.rs");
    await quoteLine();
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Relis le changement.");
    const socket = await reopenSocket();
    await greet(socket, otherLog, 0);
    await waitFor(() => expect(staged()).toBeNull());
    expect(outgoing(socket)).toEqual([]);
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("Relis le changement.");
    await receive({ type: "threads", threads: [summary(2, "Projet")] });
    await userEvent.click(screen.getByRole("button", { name: "Fichiers" }));
    await userEvent.click(screen.getByRole("tab", { name: "Modifications" }));
    await userEvent.click(await screen.findByRole("button", { name: "Commenter la ligne ajoutée 8 de src/other.rs" }));
    await submit();
    expect(outgoing(socket)).toHaveLength(1);
    expect(outgoing(socket)[0]?.text).toContain("checkout/src/other.rs:8");
    expect(outgoing(socket)[0]?.text).not.toContain("checkout/src/lib.rs");
    expect(outgoing(socket)[0]?.text).toContain("Relis le changement.");
  });

  it("drops stale quotes but keeps the text, file and model when the same log restarts mid-send", async () => {
    FakeUpload.install();
    await open(get);
    await screen.findByText("src/lib.rs");
    await quoteLine();
    await chooseModel();
    await userEvent.upload(screen.getByTestId("files"), new File(["sample"], "note.txt"));
    await act(async () => { FakeUpload.all[0]!.keep("file1"); });
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Relis ceci.{Enter}");
    const socket = FakeSocket.last();
    const first = socket.sent.at(-1);
    if (first?.type !== "send_on_model") throw new Error("no model send");
    expect(first.text).toContain("checkout/src/lib.rs:8");

    await greet(socket, log, 0);
    await greet(socket, log, 0);
    await act(async () => socket.receive({
      type: "sent_on_model", client_id: first.client_id, thread: 2, log_id: log, seq: 7,
    }));
    expect(await screen.findByText(/Envoi non confirmé/)).toBeTruthy();
    expect(staged()).toBeNull();
    expect(screen.getByDisplayValue("Relis ceci.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Retirer note.txt" })).toBeTruthy();
    expect(socket.sent.filter(({ type }) => type !== "hello")).toEqual([first]);
    await userEvent.click(screen.getByRole("button", { name: "J’ai vérifié" }));
    await submit();
    expect(socket.sent.at(-1)).toMatchObject({
      type: "send_on_model", thread: 2, model: "large", text: "Relis ceci.", attachments: ["file1"],
    });
  });

  it("rejects a stale diff even if Send is clicked before the new log is drawn", async () => {
    await open(get);
    await screen.findByText("src/lib.rs");
    await quoteLine();
    const send = screen.getByRole("button", { name: "Envoyer" });
    const socket = FakeSocket.last();
    act(() => {
      const reset = { type: "hello", log_id: log, last_seq: 0, thread: 2 } as const;
      socket.receive(reset);
      socket.receive(reset); // answer the resync before the batched redraw
      fireEvent.click(send);
    });
    expect(outgoing(socket)).toEqual([]);
    await waitFor(() => expect(staged()).toBeNull());
  });

  it("refreshes the review even when the new history reuses the same log ID and turn numbers", async () => {
    const fetch = vi.fn(get);
    await open(fetch);
    await screen.findByText("src/lib.rs");
    await inspectEarlier();
    const before = fetch.mock.calls.filter(([path]) => path === review()).length;
    await receive({ type: "hello", log_id: log, last_seq: 5, thread: 2 });
    expect(fetch.mock.calls.filter(([path]) => path === review())).toHaveLength(before);
    await greet(FakeSocket.last(), log, 5);
    await receive(user(1, "Autre"), ended(2), user(4, "Suite"), ended(5));
    await screen.findByText(file.path);
    await waitFor(() => expect(fetch.mock.calls.filter(([path]) => path === review())).toHaveLength(before + 1));
  });

  it("never puts a late file response into another selected turn", async () => {
    let resolve!: (response: Response) => void;
    const late = new Promise<Response>((done) => { resolve = done; });
    const fetch = vi.fn(async (path: string) => path === review(4) ? late : get(path));
    await open(fetch);
    await waitFor(() => expect(fetch).toHaveBeenCalledWith(review(4)));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Tour" }), "1");
    expect(await screen.findByText(/Aucune modification de texte/)).toBeTruthy();
    await act(async () => resolve(Response.json({ ...latest, files: [file] })));
    expect(screen.queryByText("src/lib.rs")).toBeNull();
  });
});
