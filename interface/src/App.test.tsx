// The whole interface over a socket the test plays the server on.

import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import type { ServerMsg } from "./protocol/generated";
import { entry, hello, summary, user } from "./test-messages";
import { FakeSocket } from "./test-socket";

/** The server sends these, and the page draws them. */
async function receive(...messages: ServerMsg[]) {
  await act(async () => {
    for (const message of messages) FakeSocket.last().receive(message);
    await new Promise((resolve) => setTimeout(resolve, 20));
  });
}

/** Opens the interface at `path`, with its socket open. */
async function open(path = "/") {
  history.pushState(null, "", path);
  render(<App />);
  await act(async () => FakeSocket.last().open());
}

const sent = () => FakeSocket.last().sent;

const SEVERAL: ServerMsg = {
  type: "threads",
  threads: [
    summary(1, "Fronde", "09:00"),
    summary(2, "Garage", "11:00", { status: "running", open_requests: 1 }),
    summary(3, "Mesurer la porte", "10:30", { parent: 2, status: "queued" }),
    summary(4, "Impôts", "10:00", { status: "failed" }),
    summary(5, "Vacances", "08:00", { archived: true, status: "done" }),
  ],
};

describe("the interface", () => {
  beforeEach(() => FakeSocket.install());
  afterEach(() => vi.unstubAllGlobals());

  it("asks the password only, under a user name for password managers", () => {
    history.pushState(null, "", "/sign-in?error=1");
    const { container } = render(<App />);
    const form = container.querySelector("form");
    expect(form?.getAttribute("action")).toBe("/auth/sign-in");
    expect(form?.getAttribute("method")).toBe("post");
    expect(screen.getByLabelText("Mot de passe").getAttribute("autocomplete")).toBe("current-password");
    expect(container.querySelector('[autocomplete="username"]')?.hasAttribute("hidden")).toBe(true);
    expect(screen.getByRole("alert").textContent).toBe("Mot de passe incorrect.");
    expect(document.title).toBe("Connexion · Fronde");
    // No socket before signing in.
    expect(FakeSocket.all).toHaveLength(0);
  });

  it("chats on the home thread, streaming the answer", async () => {
    await open();
    expect(sent()).toEqual([{ type: "hello", last_seq: 0, thread: 1 }]);
    await receive(
      hello(1, "main", 0),
      user(1, "Salut", "Vacances"),
      entry(2, { type: "tool", id: "t", title: "Consulte l'agenda", state: "running" }),
      entry(3, { type: "assistant", text: "Rien " }),
      entry(4, { type: "assistant", text: "demain." }),
    );
    const chat = screen.getByRole("list", { name: "Conversation" });
    expect(within(chat).getByText("Écrit par Vacances")).toBeTruthy();
    expect(within(chat).getByText("Consulte l'agenda").closest("p")?.textContent).toBe("Consulte l'agenda… (en cours)");
    expect(within(chat).getByText("Rien demain.")).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(sent().at(-1)).toEqual({ type: "cancel", thread: 1 });
    await receive(entry(5, { type: "turn_ended", outcome: "done" }));
    const box = screen.getByRole("textbox", { name: "Message" });
    await userEvent.type(box, "Merci{Shift>}{Enter}{/Shift}beaucoup{Enter}");
    expect(sent().at(-1)).toEqual({ type: "send", text: "Merci\nbeaucoup", thread: 1 });
    expect((box as HTMLTextAreaElement).value).toBe("");
  });

  it("lists the threads, sub-agents indented, archived folded", async () => {
    await open("/threads");
    await receive(hello(1, "main", 0), SEVERAL);
    const list = screen.getByRole("navigation", { name: "Conversations" });
    const links = within(list).getAllByRole("link");
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      "/new",
      "/t/2",
      "/t/3",
      "/t/4",
      "/",
      "/t/5",
    ]);
    expect(links[1]?.textContent).toContain("Attend ta réponse");
    expect((links[2]?.previousElementSibling as HTMLElement).style.marginInlineStart).toBe("1.25rem");
    expect(links[2]?.textContent).toContain("sous-agent");
    expect(links[3]?.textContent).toContain("Échec");
    expect(within(list).getByText("Archivées (1)")).toBeTruthy();
    expect(document.title).toBe("(1) Fronde");
  });

  it("opens a thread from the list, and keeps each thread's draft", async () => {
    await open();
    await receive(hello(1, "main", 0), SEVERAL);
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "brouillon");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    await userEvent.click(within(list).getByRole("link", { name: /Impôts/ }));
    expect(location.pathname).toBe("/t/4");
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 4 });
    await receive(hello(4, "quatre", 0));
    expect(screen.getByRole("heading", { name: "Impôts" })).toBeTruthy();
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(box().value).toBe("");
    await userEvent.click(screen.getByRole("link", { name: /Ailleurs|Garage \(1\)/ }));
    expect(location.pathname).toBe("/t/2");
    await act(async () => {
      history.back();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    await act(async () => {
      history.back();
      await new Promise((resolve) => setTimeout(resolve, 20));
    });
    expect(box().value).toBe("brouillon");
  });

  it("renames and archives a thread from its menu", async () => {
    await open("/t/4");
    await receive(hello(4, "quatre", 0), SEVERAL);
    const header = screen.getByRole("banner");
    await userEvent.click(within(header).getByRole("button", { name: "Actions : Impôts" }));
    await userEvent.click(within(header).getByRole("button", { name: "Renommer" }));
    const title = within(header).getByRole("textbox", { name: "Nouveau titre" });
    await userEvent.clear(title);
    await userEvent.type(title, "{Enter}");
    expect(within(header).getByRole("alert").textContent).toBe("Le titre est vide.");
    await userEvent.type(title, "Taxes{Enter}");
    expect(sent().at(-1)).toEqual({ type: "rename", thread: 4, title: "Taxes" });
    await userEvent.click(within(header).getByRole("button", { name: "Actions : Impôts" }));
    await userEvent.click(within(header).getByRole("button", { name: "Archiver" }));
    expect(sent().at(-1)).toEqual({ type: "archive", thread: 4, archived: true });
  });

  it("makes the main thread impossible to archive, and an archived one read-only", async () => {
    await open("/t/5");
    await receive(hello(5, "cinq", 0), SEVERAL);
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    expect(screen.getByText("Conversation archivée : désarchive-la pour lui écrire.")).toBeTruthy();
    const list = screen.getByRole("navigation", { name: "Conversations" });
    fireEvent.click(within(list).getByRole("button", { name: "Actions : Fronde" }));
    expect(within(list).getByRole("button", { name: "Renommer" })).toBeTruthy();
    expect(within(list).queryByRole("button", { name: "Archiver" })).toBeNull();
  });

  it("makes a thread with its first message, then shows it", async () => {
    await open("/new");
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Range le garage{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect(create.text).toBe("Range le garage");
    expect(screen.getByText("Création de la conversation…")).toBeTruthy();
    await receive({ type: "created", client_id: create.client_id, thread: 9 });
    expect(location.pathname).toBe("/t/9");
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 9 });
  });

  it("waits for the saved turn's replay before allowing Stop or another message", async () => {
    await open("/new");
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Encore{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    await receive({ type: "created", client_id: create.client_id, thread: 9 });
    const box = () => screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    await userEvent.type(box(), "Brouillon{Enter}");
    expect(box().value).toBe("Brouillon");
    expect((screen.getByRole("button", { name: "Envoyer" }) as HTMLButtonElement).disabled).toBe(true);
    await receive(hello(9, "neuf", 2), user(1, "Encore"));
    const stop = screen.getByRole("button", { name: "Stop" }) as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
    await userEvent.click(stop);
    expect(sent().at(-1)).toEqual({ type: "hello", last_seq: 0, thread: 9 });
    await receive(entry(2, { type: "turn_ended", outcome: "done" }));
    await userEvent.click(screen.getByRole("button", { name: "Envoyer" }));
    expect(sent().at(-1)).toEqual({ type: "send", text: "Brouillon", thread: 9 });
  });

  it("makes a thread on the provider and model picked, and names them in its header", async () => {
    const providers = [
      { id: "claude", name: "Claude", models: [] },
      { id: "codex", name: "Codex", models: [{ id: "sol", name: "Sol" }] },
    ];
    const threads: ServerMsg = { type: "threads", threads: [summary(1, "Fronde")], providers };
    await open("/new");
    await receive(hello(1, "main", 0), threads);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Fournisseur" }), "Codex");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Modèle" }), "Sol");
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "Range le garage{Enter}");
    const create = sent().at(-1);
    if (create?.type !== "create") throw new Error("no create");
    expect([create.provider, create.model]).toEqual(["codex", "sol"]);
    await receive(
      { type: "created", client_id: create.client_id, thread: 9 },
      hello(9, "neuf", 0),
      { ...threads, threads: [summary(9, "Range le garage", "10:00", { provider: "codex", model: "sol" })] },
    );
    expect(screen.getByText("Codex · Sol")).toBeTruthy();
    expect(screen.queryByRole("combobox", { name: "Fournisseur" })).toBeNull();
  });

  it("links a sub-agent's result to its thread, and shows a refused message", async () => {
    await open();
    await receive(
      hello(1, "main", 0),
      entry(1, { type: "child_ended", thread: 3, title: "Mesurer", outcome: "done", summary: "x" }),
      { type: "thread_refused", thread: 9, reason: "Conversation introuvable." },
    );
    expect(screen.getByRole("link", { name: "Mesurer" }).getAttribute("href")).toBe("/t/3");
    expect(screen.getByRole("alert").textContent).toContain("Conversation introuvable.");
    await userEvent.click(screen.getByRole("button", { name: "Fermer" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("offers no sign-out when the node asks for no password", async () => {
    await open();
    await receive(hello(1, "main", 0));
    expect(screen.getByRole("button", { name: "Se déconnecter" })).toBeTruthy();
    await receive({ type: "hello", log_id: "main", last_seq: 0, thread: 1, no_sign_in: true });
    expect(screen.queryByRole("button", { name: "Se déconnecter" })).toBeNull();
  });

  it("hides the subscription meter when there are no accounts or readings", async () => {
    await open();
    await receive(hello(1, "main", 0), { type: "usage", reserve: 30, accounts: [], usage: [] });
    expect(screen.queryByRole("button", { name: /^Abonnements/ })).toBeNull();
  });

  it("shows the subscription meter and its panel", async () => {
    await open();
    const accounts = [
      { account: "claude", provider: "claude", running: 2, idle: 3, queued: 1 },
      { account: "spare", provider: "claude", running: 0, idle: 0, queued: 0 },
    ];
    await receive(hello(1, "main", 0));
    expect(screen.queryByRole("button", { name: /Abonnement/ })).toBeNull();
    await receive({ type: "usage", reserve: 30, accounts, usage: [] });
    expect(screen.getByRole("button", { name: "Abonnements : utilisation inconnue" })).toBeTruthy();
    await receive({
      type: "usage",
      reserve: 30,
      accounts,
      usage: [
        {
          account: "claude",
          known_since: new Date().toISOString(),
          windows: [{ kind: "session", used: 0.72, as_of: new Date().toISOString() }],
        },
      ],
    });
    const pill = screen.getByRole("button", { name: "Abonnements : 5 h : 72 % utilisé" });
    expect(pill.textContent).toBe("5 h 72 %");
    expect(pill.dataset.level).toBe("paused");
    await userEvent.click(pill);
    const panel = screen.getByRole("group", { name: "Utilisation des abonnements" });
    expect(panel.textContent).toContain("réserve atteinte");
    expect(panel.textContent).toContain("2 en cours, 3 au repos, 1 en attente");
    expect(panel.textContent).toContain("spare");
    expect(panel.textContent).toContain("Utilisation inconnue");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("group", { name: "Utilisation des abonnements" })).toBeNull();
  });

  it("says that it reconnects, and sends nothing meanwhile", async () => {
    await open();
    await receive(hello(1, "main", 0));
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "brouillon");
    await act(async () => {
      FakeSocket.last().drop(1006);
    });
    expect(screen.getByRole("status").textContent).toBe("Reconnexion…");
    expect(screen.getByRole("button", { name: "Envoyer" }).hasAttribute("disabled")).toBe(true);
    await userEvent.type(screen.getByRole("textbox", { name: "Message" }), "{Enter}");
    expect((screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement).value).toBe("brouillon");
  });

  it("lists the waiting cards in the tray, and scrolls to the one picked", async () => {
    const scrolled = vi.fn();
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled(this.id);
    };
    await open();
    await receive(
      hello(1, "main", 0),
      SEVERAL,
      user(1, "Salut"),
      entry(2, {
        type: "request",
        id: 7,
        card: { kind: "permission", title: "Lancer la sauvegarde", options: [] },
        woken_by: { thread: 3, title: "Mesurer" },
        carries: 1,
      }),
    );
    const tray = screen.getByRole("navigation", { name: "Demandes en attente" });
    expect(within(tray).getByRole("status").textContent).toBe("2 demandes en attente");
    expect(within(tray).getByRole("link", { name: "Garage (1)" }).getAttribute("href")).toBe("/t/2");
    await userEvent.click(within(tray).getByRole("button", { name: "Lancer la sauvegarde" }));
    expect(scrolled).toHaveBeenCalledWith("request-7");
    expect(screen.getByText("Tour lancé par le résultat du sous-agent « Mesurer » (#3)")).toBeTruthy();
    expect(screen.getByText("Ce tour transmet 1 résultat de sous-agent")).toBeTruthy();
    expect(document.title).toBe("(2) Fronde");
  });

  it("goes back from the list to the shown thread, and shows a refusal there too", async () => {
    await open("/t/4");
    await receive(hello(4, "quatre", 0), SEVERAL);
    await userEvent.click(screen.getByRole("link", { name: "Conversations" }));
    expect(location.pathname).toBe("/threads");
    await receive({ type: "thread_refused", thread: 9, reason: "Conversation introuvable." });
    expect(screen.getByRole("alert").textContent).toContain("Conversation introuvable.");
    expect(screen.getByRole("heading", { name: "Conversations" })).toBeTruthy();
    await userEvent.click(screen.getByRole("link", { name: "Retour à la conversation" }));
    expect(location.pathname).toBe("/t/4");
  });

  it("keeps every action a link or a button with a name, and arrow keys move along the list", async () => {
    await open("/t/2");
    await receive(hello(2, "deux", 0), SEVERAL);
    for (const control of document.querySelectorAll("a, button")) {
      const name = control.getAttribute("aria-label") ?? control.textContent;
      expect(name?.trim(), control.outerHTML).toBeTruthy();
    }
    expect(document.querySelector("[tabindex]")).toBeNull();
    for (const icon of document.querySelectorAll("svg")) expect(icon.getAttribute("aria-hidden")).toBe("true");
    const list = screen.getByRole("navigation", { name: "Conversations" });
    const garage = within(list).getByRole("link", { name: /^Garage/ });
    expect(garage.getAttribute("aria-current")).toBe("page");
    garage.focus();
    await userEvent.keyboard("{ArrowDown}");
    expect(document.activeElement?.getAttribute("href")).toBe("/t/3");
    await userEvent.keyboard("{ArrowUp}");
    expect(document.activeElement).toBe(garage);
    expect(screen.queryByRole("button", { name: /^Abonnement/ })).toBeNull();
  });
});
