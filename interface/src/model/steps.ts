// How a turn's steps (tool calls and thinking) gather under one line, and consecutive commands
// under another.

import type { Item, Row, Turn } from "./chat";

export type ToolItem = Extract<Item, { kind: "tool" }>;

export type Step =
  | { type: "row"; row: Row }
  /** Two commands or more in a row. */
  | { type: "commands"; key: string; rows: Row[] };

export type Block =
  | { type: "row"; row: Row }
  | {
      type: "work";
      key: string;
      steps: Step[];
      startedAt: number | undefined;
      endedAt: number | undefined;
      /** The turn still runs. */
      live: boolean;
    };

export function isCommand(item: Item): item is ToolItem {
  return item.kind === "tool" && item.detail?.kind === "execute";
}

function isStep({ item }: Row): boolean {
  return item.kind === "tool" || item.kind === "thought";
}

/**
 * The chat's blocks: each turn's steps in one, where its first step is. What the agent said
 * between two steps goes with them; its answer after the last step, request cards, notices and
 * the rest stay outside. `running`: the turn that still runs.
 */
export function blocks(rows: readonly Row[], turns: readonly Turn[], running: number | undefined): Block[] {
  const out: Block[] = [];
  let start = 0;
  while (start < rows.length) {
    const turn = rows[start]?.turn ?? 0;
    let end = start;
    while (end < rows.length && rows[end]?.turn === turn) end += 1;
    out.push(...turnBlocks(rows.slice(start, end), turns[turn], turn === running));
    start = end;
  }
  return out;
}

function turnBlocks(rows: Row[], turn: Turn | undefined, live: boolean): Block[] {
  const first = rows.findIndex(isStep);
  const alone = (row: Row): Block => ({ type: "row", row });
  if (first === -1) return rows.map(alone);
  const last = rows.findLastIndex(isStep);
  const inside = (row: Row, index: number) =>
    isStep(row) || (row.item.kind === "assistant" && index > first && index < last);
  return [
    ...rows.slice(0, first).map(alone),
    {
      type: "work",
      key: `work-${rows[first]?.key}`,
      steps: group(rows.filter(inside)),
      startedAt: time(turn?.startedAt),
      endedAt: time(turn?.endedAt),
      live,
    },
    ...rows.filter((row, index) => index > first && !inside(row, index)).map(alone),
  ];
}

function group(rows: Row[]): Step[] {
  const steps: Step[] = [];
  for (const row of rows) {
    const previous = steps.at(-1);
    if (isCommand(row.item)) {
      if (previous?.type === "commands") {
        previous.rows.push(row);
        continue;
      }
      if (previous?.type === "row" && isCommand(previous.row.item)) {
        steps[steps.length - 1] = { type: "commands", key: previous.row.key, rows: [previous.row, row] };
        continue;
      }
    }
    steps.push({ type: "row", row });
  }
  return steps;
}

function time(at: string | undefined): number | undefined {
  const ms = Date.parse(at ?? "");
  return Number.isNaN(ms) ? undefined : ms;
}

/** « 17 s », « 2 min 5 s », « 1 h 3 min ». Never under a second. */
export function duration(ms: number): string {
  const seconds = Math.max(1, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return seconds % 60 === 0 ? `${minutes} min` : `${minutes} min ${seconds % 60} s`;
  return `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

/** The line of a turn's steps. `now`: the time to count a running turn to. */
export function workLabel(block: Extract<Block, { type: "work" }>, now: number): string {
  const { startedAt, endedAt, live } = block;
  if (startedAt === undefined) return live ? "Travaille" : "A travaillé";
  if (live) return `Travaille depuis ${duration(now - startedAt)}`;
  return endedAt === undefined ? "A travaillé" : `A travaillé ${duration(endedAt - startedAt)}`;
}

/** The line of a group of commands. */
export function commandsLabel(rows: readonly Row[]): string {
  const failed = rows.filter(({ item }) => item.kind === "tool" && item.status === "failed").length;
  const label = `${rows.length} commandes lancées`;
  return failed === 0 ? label : `${label}, ${failed} en échec`;
}

/** The last part of a path. */
export function fileName(path: string): string {
  return path.split(/[/\\]/).filter(Boolean).at(-1) ?? path;
}
