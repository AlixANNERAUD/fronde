import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { Chat, type Row } from "../model/chat";
import { blocks } from "../model/steps";
import type { Send } from "../page";
import type { ServerMsg } from "../protocol/generated";
import { ended, entry, user } from "../test-messages";
import { RowView } from "./Rows";
import { Work } from "./Steps";

const unusedSend: Send = () => true;
const draw = ({ item }: Row) => <RowView item={item} open send={unusedSend} />;

const command = (seq: number, id: string, state: "running" | "done" | "failed", output?: string) =>
  entry(seq, {
    type: "tool",
    id,
    title: id,
    state,
    detail: { kind: "execute", command: id, ...(output !== undefined && { output, exit: 0 }) },
  });

const thought = entry(2, { type: "thought", text: "Je vais lister le dossier." });

function work(...messages: ServerMsg[]) {
  const chat = new Chat();
  for (const message of messages) chat.apply(message);
  const block = blocks(chat.rows, chat.turns, chat.running ? chat.turns.length - 1 : undefined).find(
    (block) => block.type === "work",
  );
  if (block?.type !== "work") throw new Error("no work block");
  return <Work block={block} render={draw} />;
}

describe("a turn's steps", () => {
  it("stay under one line once the turn ended, then open down to a command's output", async () => {
    const reader = userEvent.setup();
    render(
      work(user(1, "Vas-y"), thought, command(3, "ls -a", "done", "Cargo.toml"), command(4, "pwd", "done", "/w"), ended(5)),
    );
    expect(screen.queryByRole("list", { name: "Étapes" })).toBeNull();
    await reader.click(screen.getByText("A travaillé 1 s"));
    // Thinking and the group of commands show closed.
    expect(screen.getByText("Réflexion").closest("details")?.open).toBe(false);
    expect(screen.queryByText("Je vais lister le dossier.")).toBeNull();
    expect(screen.queryByText("ls -a")).toBeNull();
    await reader.click(screen.getByText("Réflexion"));
    expect(screen.getByText("Je vais lister le dossier.")).toBeTruthy();
    await reader.click(screen.getByText("2 commandes lancées"));
    await reader.click(screen.getByText("ls -a"));
    expect(screen.getByText("Cargo.toml")).toBeTruthy();
    expect(screen.getByText("Code de sortie : 0")).toBeTruthy();
    await reader.click(screen.getByText("A travaillé 1 s"));
    expect(screen.queryByRole("list", { name: "Étapes" })).toBeNull();
  });

  it("show open while the turn runs, and close at its end unless the reader chose", async () => {
    const running = [user(1, "Vas-y"), command(2, "sleep 5", "running")];
    const { rerender } = render(work(...running));
    expect(screen.getByText(/^Travaille depuis /)).toBeTruthy();
    expect(screen.getByText("sleep 5")).toBeTruthy();
    rerender(work(...running, command(3, "sleep 5", "done"), ended(4)));
    expect(screen.queryByText("sleep 5")).toBeNull();
  });

  it("keeps the reader's choice when the turn ends", async () => {
    const reader = userEvent.setup();
    const running = [user(1, "Vas-y"), command(2, "sleep 5", "running")];
    const { rerender } = render(work(...running));
    const line = screen.getByText(/^Travaille depuis /);
    await reader.click(line);
    await reader.click(line);
    rerender(work(...running, command(3, "sleep 5", "done"), ended(4)));
    expect(screen.getByText("sleep 5")).toBeTruthy();
  });

  it("name the files a change touched", () => {
    render(
      draw({
        key: "1",
        seq: 1,
        turn: 1,
        item: {
          kind: "tool",
          id: "e",
          title: "Edit /work/src/main.rs",
          status: "done",
          detail: { kind: "edit", files: [{ path: "/work/src/main.rs", line: 4 }] },
        },
      }),
    );
    expect(screen.getByText("Modification : main.rs")).toBeTruthy();
  });
});
