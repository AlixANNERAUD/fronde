import { describe, expect, it } from "vitest";
import type { Card, Event, ServerMsg } from "../protocol/generated";
import { assistant, ended, entry, hello, user } from "../test-messages";
import { Chat, heldNotice, type Item } from "./chat";

function chatWith(...messages: ServerMsg[]): Chat {
  const chat = new Chat();
  for (const message of messages) chat.apply(message);
  return chat;
}

const items = (chat: Chat): Item[] => chat.rows.map((row) => row.item);
const notices = (chat: Chat) =>
  items(chat).flatMap((item) => (item.kind === "notice" ? [item.text] : []));

const childEnded = (seq: number, thread: number, outcome: "done" | "archived" = "done") =>
  entry(seq, {
    type: "child_ended",
    thread,
    title: `Sous-tâche ${thread}`,
    outcome,
    summary: "Fini.",
  });

const tool = (seq: number, id: string, state: "running" | "done" | "failed") =>
  entry(seq, { type: "tool", id, title: state === "running" ? `Outil ${id}` : "", state });

const QUESTION: Card = {
  kind: "form",
  fields: [
    {
      type: "choice",
      key: "q1",
      question: "Laquelle ?",
      options: [{ label: "Mealie" }, { label: "Seerr" }],
      multi: false,
      other: true,
      required: true,
    },
  ],
};

const question = (seq: number, id: number) => entry(seq, { type: "request", id, card: QUESTION });
const closed = (seq: number, id: number, outcome: Extract<Event, { type: "request_closed" }>["outcome"], by = "alix") =>
  entry(seq, { type: "request_closed", id, outcome, by });

describe("chat", () => {
  it("merges chunks into one bubble that keeps its key", () => {
    const chat = chatWith(user(1, "Salut"), assistant(2, "Bonjour "), assistant(3, "Alix !"));
    const bubble = chat.rows[1];
    chat.apply(assistant(4, " Je regarde."));
    expect(chat.rows[1]).not.toBe(bubble);
    expect(chat.rows[1]?.key).toBe(bubble?.key);
    chat.apply(tool(5, "t", "running"));
    chat.apply(assistant(6, "Rien demain."));
    expect(items(chat).map((item) => ("text" in item ? item.text : item.kind))).toEqual([
      "Salut",
      "Bonjour Alix ! Je regarde.",
      "tool",
      "Rien demain.",
    ]);
    for (const message of [ended(7), user(8, "Merci"), assistant(9, "De rien.")]) chat.apply(message);
    expect(chat.rows).toHaveLength(6);
  });

  it("ignores entries replayed after a reconnection", () => {
    const chat = chatWith(user(1, "Salut"), assistant(2, "Bonjour"));
    chat.apply(user(1, "Salut"));
    chat.apply(assistant(2, "Bonjour"));
    expect(chat.lastSeq).toBe(2);
    expect(chat.rows).toHaveLength(2);
  });

  it("keeps a wake's streamed answer separate from the owner's preceding answer", () => {
    const chat = chatWith(
      user(1, "Commence"), childEnded(2, 7), assistant(3, "Première réponse."), ended(4),
      entry(5, { type: "woken", child_ended: 2 }),
      assistant(6, "Résultat "), assistant(7, "reçu."),
    );
    expect(chat.rows.filter(({ item }) => item.kind === "assistant")).toMatchObject([
      { turn: 1, seq: 3, item: { text: "Première réponse." } },
      { turn: 2, seq: 6, item: { text: "Résultat reçu." } },
    ]);
  });

  it("starts a review's thinking at its own entry without inheriting the last turn's truncation", () => {
    const chat = chatWith(
      user(1, "Vérifie"), entry(2, { type: "thought", text: "Première étape.", truncated: true }),
      ended(3), entry(4, { type: "proposal_review" }),
      entry(5, { type: "thought", text: "Revue " }), entry(6, { type: "thought", text: "en cours." }),
    );
    expect(chat.rows.filter(({ item }) => item.kind === "thought")).toMatchObject([
      { turn: 1, seq: 2, item: { text: "Première étape.", truncated: true } },
      { turn: 2, seq: 5, item: { text: "Revue en cours.", truncated: false } },
    ]);
  });

  it("runs until the turn ends", () => {
    const chat = new Chat();
    expect(chat.running).toBe(false);
    chat.apply(user(1, "Salut"));
    expect(chat.running).toBe(true);
    chat.apply(assistant(2, "Bonjour"));
    expect(chat.running).toBe(true);
    chat.apply(ended(3));
    expect(chat.running).toBe(false);
    chat.apply(entry(4, { type: "notice", text: "Occupé." }));
    expect(chat.running).toBe(false);
  });

  it.each(["done", "cancelled", "refused", "limit", "error"] as const)(
    "keeps the logged outcome %s even if the terminal entry is replayed",
    (outcome) => {
      const chat = chatWith(hello(1, "main", 0), user(1, "Salut"));
      expect(chat.turns.at(-1)).toMatchObject({ phase: "open" });
      chat.apply(ended(2, outcome));
      chat.apply(hello(1, "main", 2));
      chat.apply(ended(2, outcome));
      expect(chat.turns).toHaveLength(2);
      expect(chat.turns.at(-1)).toMatchObject({ phase: "ended", outcome });
      expect(chat.running).toBe(false);
    },
  );

  it("keeps a refusal with its turn when a wake follows but never runs", () => {
    const chat = chatWith(user(1, "Salut"), childEnded(2, 7), ended(3, "refused"));
    expect(chat.turns.at(-1)).toMatchObject({ phase: "waiting" });
    expect(chat.rows.at(-1)).toMatchObject({ turn: 1, item: { kind: "notice" } });
    chat.apply(entry(4, { type: "wakes_held", count: 1, reason: "stopped" }));
    expect(chat.turns[1]).toMatchObject({ phase: "ended", outcome: "refused" });
    expect(chat.turns[2]).toMatchObject({ phase: "held" });
    expect(chat.running).toBe(false);
  });

  it("runs the wake turns of sub-agents' results, one after the other", () => {
    const chat = chatWith(
      childEnded(1, 7),
      entry(2, { type: "woken", child_ended: 1 }),
      assistant(3, "Le sous-agent "),
      assistant(4, "a fini."),
    );
    expect(chat.running).toBe(true);
    chat.apply(ended(5));
    expect(chat.running).toBe(false);
    for (const message of [user(6, "Salut"), childEnded(7, 8), childEnded(8, 9), ended(9)]) {
      chat.apply(message);
    }
    expect(chat.running).toBe(true);
    chat.apply(ended(10, "cancelled"));
    expect(chat.running).toBe(true);
    chat.apply(ended(11));
    expect(chat.running).toBe(false);
    expect(items(chat)[1]).toEqual({ kind: "assistant", text: "Le sous-agent a fini." });
    expect(items(chat).filter((item) => item.kind === "child_ended")).toHaveLength(3);
  });

  it("keeps a wake that waits while a proposal review runs", () => {
    const chat = chatWith(user(1, "Va"), childEnded(2, 7), ended(3));
    expect(chat.running).toBe(true);
    chat.apply(entry(4, { type: "proposal_review" }));
    expect(chat.running).toBe(true);
    chat.apply(ended(5));
    // The wake that waited now runs.
    expect(chat.running).toBe(true);
    chat.apply(entry(6, { type: "woken", child_ended: 2 }));
    chat.apply(ended(7));
    expect(chat.running).toBe(false);
    expect(chat.turns.filter(({ phase }) => phase === "waiting")).toHaveLength(0);
    expect(items(chat).map((item) => item.kind)).toEqual(["user", "child_ended"]);
  });

  it("opens no turn for held results or an archived sub-agent", () => {
    const chat = chatWith(childEnded(1, 7), entry(2, { type: "wakes_held", count: 1 }));
    expect(chat.running).toBe(false);
    for (const message of [
      user(3, "Va"),
      childEnded(4, 8),
      entry(5, { type: "wakes_held", count: 2 }),
      ended(6, "cancelled"),
      childEnded(7, 9, "archived"),
    ]) {
      chat.apply(message);
    }
    expect(chat.running).toBe(false);
    expect(notices(chat)).toEqual([
      "1 résultat de sous-agent en attente, envoie un message pour le recevoir",
      "2 résultats de sous-agents en attente, envoie un message pour les recevoir",
      "Réponse interrompue.",
    ]);
  });

  it("says which window of the reserve holds results", () => {
    const reason = { reserve: { window: "session", used: 72 } } as const;
    const chat = chatWith(childEnded(1, 7), entry(2, { type: "wakes_held", count: 1, reason }));
    expect(chat.running).toBe(false);
    expect(notices(chat)).toEqual([
      "1 résultat de sous-agent gardé pour ton prochain message : réserve de quota atteinte (5 h : 72 %)",
    ]);
    expect(heldNotice(2, { reserve: { window: "weekly" } })).toBe(
      "2 résultats de sous-agents gardés pour ton prochain message : réserve de quota atteinte (semaine)",
    );
    expect(heldNotice(2, "stopped")).toBe(heldNotice(2, "budget"));
  });

  it("follows each tool call, and interrupts those left running", () => {
    const chat = chatWith(
      user(1, "Go"),
      tool(2, "a", "running"),
      tool(3, "b", "running"),
      tool(4, "a", "done"),
      tool(5, "b", "failed"),
      tool(6, "c", "running"),
      ended(7, "cancelled"),
    );
    expect(items(chat).flatMap((item) => (item.kind === "tool" ? [[item.title, item.status]] : []))).toEqual([
      ["Outil a", "done"],
      ["Outil b", "failed"],
      ["Outil c", "interrupted"],
    ]);
  });

  it("keeps an old permission open only while its turn runs", () => {
    const asked = (seq: number, id: number) => entry(seq, { type: "permission", id, title: "Écrire" });
    const chat = chatWith(user(1, "Go"), asked(2, 1), asked(3, 2));
    const statuses = () => items(chat).flatMap((item) => (item.kind === "permission" ? [item.status] : []));
    expect(statuses()).toEqual(["open", "open"]);
    chat.apply(entry(4, { type: "permission_answered", id: 1, allowed: true }));
    expect(statuses()).toEqual(["allowed", "open"]);
    chat.apply(ended(5));
    expect(statuses()).toEqual(["allowed", "expired"]);
    chat.apply(user(6, "Encore"));
    chat.apply(asked(7, 1));
    chat.apply(entry(8, { type: "permission_answered", id: 1, allowed: false }));
    expect(statuses()).toEqual(["allowed", "expired", "refused"]);
  });

  it("closes a secret request when the server saves it", () => {
    const card: Card = { kind: "secret", label: "Mot de passe", reason: "Pour l'agenda." };
    const chat = chatWith(hello(1, "main", 0), user(1, "Go"), entry(2, { type: "request", id: 9, card }));
    expect(chat.openRequests()).toMatchObject([{ id: 9 }]);
    const outcome = { type: "saved", kept: "conversation" } as const;
    chat.apply(closed(3, 9, outcome));
    expect(chat.openRequests()).toEqual([]);
    expect(items(chat)[1]).toMatchObject({ outcome });
  });

  it("keeps a request open until its close, and shows a refused answer", () => {
    const chat = chatWith(user(1, "Go"), question(2, 7), ended(3));
    chat.apply({ type: "refused", id: 7, reason: "Réponds à cette question." });
    const rows = [...chat.rows];
    chat.apply({ type: "refused", id: 8, reason: "x" });
    expect(chat.rows).toEqual(rows);
    expect(chat.openRequests()).toMatchObject([{ id: 7, refusal: "Réponds à cette question." }]);
    chat.apply(closed(4, 7, { type: "answered", summary: "Seerr" }));
    chat.apply(closed(5, 7, { type: "expired" }));
    expect(chat.openRequests()).toEqual([]);
    expect(items(chat)[1]).toMatchObject({ outcome: { type: "answered", summary: "Seerr" } });
  });

  it("names who answered unless it is the viewer", () => {
    const chat = chatWith(
      hello(1, "a", 0),
      question(1, 1),
      question(2, 2),
      closed(3, 1, { type: "declined" }),
      closed(4, 2, { type: "declined" }, "sam"),
    );
    expect(items(chat).map((item) => (item.kind === "request" ? item.by : null))).toEqual([
      undefined,
      "sam",
    ]);
  });

  it("starts over when the server's log is another or shorter", () => {
    for (const next of [hello(1, "b", 5), hello(1, "a", 1)]) {
      const chat = chatWith(hello(1, "a", 2), user(1, "Un"), assistant(2, "A"));
      const key = chat.rows[0]?.key;
      chat.apply(next);
      expect(chat.lastSeq).toBe(0);
      chat.apply(user(1, "Deux"));
      expect(chat.rows).toHaveLength(1);
      expect(chat.rows[0]?.key).not.toBe(key);
    }
    const kept = chatWith(hello(1, "a", 2), user(1, "Un"), assistant(2, "A"));
    kept.apply(hello(1, "a", 3));
    kept.apply(assistant(3, "C"));
    expect(kept.rows).toHaveLength(2);
    expect(kept.lastSeq).toBe(3);
  });

  it("says why a turn ended", () => {
    const chat = chatWith(
      user(1, "a"),
      ended(2, "refused"),
      user(3, "b"),
      ended(4, "limit"),
      user(5, "c"),
      ended(6, "error"),
    );
    expect(notices(chat)).toEqual(["Fronde a refusé de répondre.", "Limite d'utilisation atteinte."]);
  });

  it("displays only the review line and a new answer for a team result", () => {
    for (const [reviewed, status] of [
      [true, "Vérifié par un second modèle"],
      [false, "Non vérifié par un second modèle"],
    ] as const) {
      const chat = chatWith(
        user(1, "Écrire le résultat"),
        assistant(2, "Première réponse"),
        entry(3, { type: "team_follow_up", thread: 3 }),
        entry(4, {
          type: "team_result",
          text: "Result from provider/model on account (Done).",
          reviewed,
          replacement: "Réponse corrigée",
        }),
        ended(5),
      );
      expect(items(chat).slice(1)).toEqual([
        { kind: "assistant", text: "Première réponse" },
        { kind: "team_result", status, replacement: "Réponse corrigée" },
      ]);
    }
  });
});
