import { describe, expect, it } from "vitest";
import type { ServerMsg, ToolState } from "../protocol/generated";
import { assistant, ended, entry, user } from "../test-messages";
import { Chat } from "./chat";
import { blocks, commandsLabel, duration, workLabel, type Block } from "./steps";

function chatWith(...messages: ServerMsg[]): Chat {
  const chat = new Chat();
  for (const message of messages) chat.apply(message);
  return chat;
}

const command = (seq: number, id: string, state: ToolState = "done", text = id) =>
  entry(seq, { type: "tool", id, title: text, state, detail: { kind: "execute", command: text } });

const shown = (chat: Chat) => blocks(chat.rows, chat.turns, chat.running ? chat.turns.length - 1 : undefined);

/** A block as a word, a work block with its steps. */
const outline = (block: Block): string =>
  block.type === "row"
    ? block.row.item.kind
    : `work(${block.steps
        .map((step) => (step.type === "row" ? step.row.item.kind : `${step.rows.length} commands`))
        .join(" ")})`;

const work = (chat: Chat) => {
  const block = shown(chat).find((block) => block.type === "work");
  if (block?.type !== "work") throw new Error("no work block");
  return block;
};

describe("steps of a turn", () => {
  it("groups consecutive commands only", () => {
    const chat = chatWith(
      user(1, "Vérifie"),
      command(2, "ls"),
      command(3, "pwd"),
      entry(4, { type: "tool", id: "m", title: "Chercher dans la mémoire", state: "done" }),
      command(5, "date"),
      ended(6),
    );
    expect(shown(chat).map(outline)).toEqual(["user", "work(2 commands tool tool)"]);
  });

  it("keeps the answer outside and takes in what was said between two steps", () => {
    const chat = chatWith(
      user(1, "Vérifie"),
      assistant(2, "Je regarde."),
      command(3, "ls"),
      assistant(4, "Puis la date."),
      command(5, "date"),
      assistant(6, "Tout va bien."),
      ended(7),
    );
    expect(shown(chat).map(outline)).toEqual(["user", "assistant", "work(tool assistant tool)", "assistant"]);
  });

  it("keeps request cards and notices outside the group", () => {
    const chat = chatWith(
      user(1, "Vérifie"),
      command(2, "ls"),
      entry(3, { type: "request", id: 9, card: { kind: "form", fields: [] } }),
      entry(4, { type: "notice", text: "Attention." }),
      command(5, "date"),
    );
    expect(shown(chat).map(outline)).toEqual(["user", "work(2 commands)", "request", "notice"]);
  });

  it("makes one group for each turn that has steps", () => {
    const chat = chatWith(
      user(1, "Un"),
      command(2, "ls"),
      ended(3),
      user(4, "Deux"),
      assistant(5, "Rien à faire."),
      ended(6),
      user(7, "Trois"),
      command(8, "date"),
      ended(9),
    );
    expect(shown(chat).map(outline)).toEqual(["user", "work(tool)", "user", "assistant", "user", "work(tool)"]);
  });

  it("counts a running turn and names the duration of an ended one", () => {
    const chat = chatWith(
      entry(1, { type: "user", text: "Vas-y" }, "2026-11-17T10:00:00Z"),
      command(2, "ls", "running"),
    );
    const start = Date.parse("2026-11-17T10:00:00Z");
    expect(work(chat).live).toBe(true);
    expect(workLabel(work(chat), start + 12_000)).toBe("Travaille depuis 12 s");
    chat.apply(command(3, "ls"));
    chat.apply(entry(4, { type: "turn_ended", outcome: "done" }, "2026-11-17T10:00:17Z"));
    expect(work(chat).live).toBe(false);
    expect(workLabel(work(chat), start + 60_000)).toBe("A travaillé 17 s");
  });

  it("writes durations", () => {
    expect([200, 17_400, 120_000, 125_000, 3_780_000].map(duration)).toEqual([
      "1 s",
      "17 s",
      "2 min",
      "2 min 5 s",
      "1 h 3 min",
    ]);
  });

  it("counts the failed commands of a group", () => {
    const chat = chatWith(user(1, "Vas-y"), command(2, "ls"), command(3, "false", "failed"));
    const step = work(chat).steps[0];
    expect(step?.type === "commands" && commandsLabel(step.rows)).toBe("2 commandes lancées, 1 en échec");
  });
});

describe("a tool call and the thinking", () => {
  it("refines a running call, then ends it with what it gave", () => {
    const chat = chatWith(
      user(1, "Vas-y"),
      entry(2, { type: "tool", id: "t", title: "Terminal", state: "running", detail: { kind: "execute" } }),
      command(3, "t", "running", "git status"),
      entry(4, { type: "tool", id: "t", title: "", state: "done", detail: { output: "propre", exit: 0 } }),
    );
    expect(chat.rows.map((row) => row.item)).toEqual([
      expect.objectContaining({ kind: "user" }),
      {
        kind: "tool",
        id: "t",
        title: "git status",
        status: "done",
        detail: { kind: "execute", command: "git status", output: "propre", exit: 0 },
      },
    ]);
  });

  it("merges the chunks of one thought", () => {
    const chat = chatWith(
      user(1, "Vas-y"),
      entry(2, { type: "thought", text: "Je dois " }),
      entry(3, { type: "thought", text: "lister.", truncated: true }),
      command(4, "ls"),
      entry(5, { type: "thought", text: "Fini." }),
    );
    expect(chat.rows.slice(1).map((row) => row.item)).toMatchObject([
      { kind: "thought", text: "Je dois lister.", truncated: true },
      { kind: "tool" },
      { kind: "thought", text: "Fini.", truncated: false },
    ]);
  });
});
