// The simple mode: one conversation, its cards, and nothing a developer needs.

import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../App";
import type { ServerMsg } from "../protocol/generated";
import { assistant, ended, entry, summary, user } from "../test-messages";
import { FakeSocket } from "../test-socket";

async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

async function open(path = "/") {
  history.pushState(null, "", path);
  render(<App />);
  await act(async () => FakeSocket.last().open());
}

const hello = (thread: number): ServerMsg => ({
  type: "hello",
  log_id: `log-${thread}`,
  last_seq: 0,
  thread,
  simple: true,
});

const SEVERAL: ServerMsg = {
  type: "threads",
  threads: [summary(1, "Fronde", "09:00"), summary(2, "Budget de novembre", "11:00", { open_requests: 1 })],
  // Providers to choose from: the simple mode still shows no picker and no model label.
  providers: [{ id: "claude", name: "Claude", models: [{ id: "opus", name: "Opus" }] }],
};

const USAGE: ServerMsg = {
  type: "usage",
  reserve: 30,
  usage: [
    {
      account: "claude",
      known_since: new Date().toISOString(),
      windows: [{ kind: "session", used: 0.72, as_of: new Date().toISOString() }],
    },
  ],
};

const CARD = entry(2, {
  type: "request",
  id: 7,
  card: { kind: "permission", title: "Lire tes opérations", options: [{ id: "yes", kind: "allow_once" }] },
});

describe("the simple mode", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => vi.unstubAllGlobals());

  it("shows neither mode's controls before the node says which it is", async () => {
    await open();
    expect(screen.queryByRole("link", { name: "Conversations" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Nouvelle conversation" })).toBeNull();
  });

  it("waits for the mode before showing a composer on another thread", async () => {
    await open("/t/2");
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    await receive(hello(2), SEVERAL, CARD);
    expect(screen.getByRole("button", { name: "Autoriser une fois" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "Fournisseur" })).toBeNull();
    expect(screen.queryByText(/modèle par défaut/i)).toBeNull();
  });

  it("shows one conversation: no thread list, no new thread, no meter", async () => {
    await open();
    await receive(hello(1), SEVERAL, USAGE);
    expect(screen.getByRole("heading", { name: "Fronde" })).toBeTruthy();
    expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull();
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.queryByRole("link", { name: "Conversations" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Nouvelle conversation" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Abonnement/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Actions/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Se déconnecter" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();
  });

  it("says that Fronde works instead of showing tools and sub-agents", async () => {
    await open();
    await receive(
      hello(1),
      user(1, "Mon budget"),
      entry(2, { type: "tool", id: "t", title: "mcp__fronde__search", state: "running" }),
      entry(3, { type: "thought", text: "Je consulte les comptes." }),
    );
    const chat = screen.getByRole("list", { name: "Conversation" });
    expect(within(chat).getByRole("status").textContent).toBe("Fronde travaille…");
    expect(chat.textContent).not.toContain("mcp__fronde__search");
    expect(chat.textContent).not.toContain("Réflexion");
    await receive(
      entry(4, { type: "child_ended", thread: 2, title: "Lire la banque", outcome: "done", summary: "x" }),
      assistant(5, "Voici."),
      ended(6),
      entry(7, { type: "wakes_held", count: 1 }),
    );
    expect(within(chat).queryByRole("status")).toBeNull();
    expect(chat.textContent).not.toContain("A travaillé");
    expect(chat.textContent).not.toContain("Lire la banque");
    expect(chat.textContent).not.toContain("sous-agent");
    expect(within(chat).getByText("Écris à Fronde pour recevoir la suite.")).toBeTruthy();
  });

  it("shows a card without saying that it works, and without naming sub-agents", async () => {
    await open();
    await receive(
      hello(1),
      user(1, "Mon budget"),
      entry(2, {
        type: "request",
        id: 7,
        card: { kind: "permission", title: "Lire tes opérations", options: [] },
        woken_by: { thread: 2, title: "Lire la banque" },
        carries: 1,
      }),
    );
    const chat = screen.getByRole("list", { name: "Conversation" });
    expect(within(chat).getByText("Fronde demande l'autorisation")).toBeTruthy();
    expect(within(chat).queryByRole("status")).toBeNull();
    expect(chat.textContent).not.toContain("sous-agent");
  });

  it("uses the current language for the working status during a turn", async () => {
    const languages = vi.spyOn(navigator, "languages", "get").mockReturnValue(["en-GB"]);
    try {
      await open();
      await receive(hello(1), user(1, "Hello"));
      const chat = within(screen.getByRole("list", { name: "Conversation" }));
      expect(chat.getByRole("status").textContent).toBe("Fronde is working…");
      languages.mockReturnValue(["fr"]);
      act(() => { window.dispatchEvent(new Event("languagechange")); });
      expect(chat.getByRole("status").textContent).toBe("Fronde travaille…");
      await receive(ended(2));
      expect(chat.queryByRole("status")).toBeNull();
    } finally {
      languages.mockRestore();
    }
  });

  it("does not turn a new chat on a paired machine into a message to its existing thread", async () => {
    await open("/new?from=machines");
    expect(screen.queryByRole("textbox")).toBeNull();
    await receive(hello(1));
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.getByText(/Cette machine est en mode simple/)).toBeTruthy();
    expect(FakeSocket.last().sent.map((m) => m.type)).toEqual(["hello"]);
    await userEvent.click(screen.getByRole("link", { name: "Ouvrir la conversation existante" }));
    expect(location.pathname).toBe("/");
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();
  });

  it.each(["/threads", "/new"])("leads %s to the conversation after the hello", async (path) => {
    await open(path);
    expect(screen.queryByRole("heading", { name: "Conversations" })).toBeNull();
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    const length = history.length;
    await receive(hello(1));
    expect(location.pathname).toBe("/");
    expect(history.length).toBe(length);
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();
  });

  it("opens another thread to answer its card only, and comes back", async () => {
    await open();
    await receive(hello(1), SEVERAL);
    await userEvent.click(screen.getByRole("link", { name: "Budget de novembre (1)" }));
    expect(location.pathname).toBe("/t/2");
    await receive(hello(2), CARD);
    expect(screen.getByRole("heading", { name: "Budget de novembre" })).toBeTruthy();
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Autoriser une fois" }));
    expect(FakeSocket.last().sent.at(-1)).toEqual({
      type: "answer",
      id: 7,
      response: { type: "permission", choice: "yes" },
    });
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    expect(location.pathname).toBe("/");
    expect(screen.getByRole("textbox", { name: "Message" })).toBeTruthy();
  });
});
