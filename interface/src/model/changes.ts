import type { ChangeHistory, ChangeKind, ChangeSummary, TurnChanges } from "../protocol/generated";

function record(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function count(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

export function isChangeHistory(value: unknown): value is ChangeHistory {
  if (!record(value) || typeof value.project !== "boolean" || !Array.isArray(value.turns)) return false;
  if (!value.project && value.turns.length !== 0) return false;
  const seen = new Set<number>();
  for (const turn of value.turns) {
    if (!record(turn) || !count(turn.seq) || turn.seq === 0 || seen.has(turn.seq)
      || !count(turn.files) || !count(turn.additions) || !count(turn.deletions) || typeof turn.partial !== "boolean"
      || (turn.files === 0 && (turn.additions !== 0 || turn.deletions !== 0))) return false;
    seen.add(turn.seq);
  }
  return true;
}

/** The detail and its saved summary describe the same immutable observation, including its omissions. */
export function isTurnFor(value: unknown, summary: ChangeSummary): value is TurnChanges {
  if (!record(value) || value.seq !== summary.seq || value.partial !== summary.partial
    || !Array.isArray(value.files) || value.files.length !== summary.files) return false;
  const paths = new Set<string>();
  let additions = 0;
  let deletions = 0;
  for (const file of value.files) {
    if (!record(file) || typeof file.path !== "string" || !file.path || paths.has(file.path)
      || (file.change !== "added" && file.change !== "modified" && file.change !== "deleted")
      || typeof file.patch !== "string") return false;
    paths.add(file.path);
    const lines = patchLines(file.patch, file.change);
    if (!lines) return false;
    const plus = lines.filter(({ text }) => text.startsWith("+")).length;
    const minus = lines.filter(({ text }) => text.startsWith("-")).length;
    if (plus !== file.additions || minus !== file.deletions) return false;
    additions += plus;
    deletions += minus;
  }
  return additions === summary.additions && deletions === summary.deletions;
}

export type PatchLine = { text: string; before?: number; after?: number };

/** Number only complete hunks from the node, never guess a line from a truncated patch. */
export function patchLines(patch: string, kind?: ChangeKind): PatchLine[] | undefined {
  if (!patch) return kind === "modified" ? undefined : [];
  if (!patch.endsWith("\n")) return;
  const rows: PatchLine[] = [];
  // Positions are zero-based, exclusive on the right, including a hunk's empty side.
  let old = 0, endOld = 0, next = 0, endNext = 0;
  let changed = false, previous = "", oldEof = false, newEof = false;
  for (const text of patch.slice(0, -1).split("\n")) {
    if (text.startsWith("@@")) {
      const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@$/.exec(text);
      if (!h || old !== endOld || next !== endNext || (rows.length && !changed)) return;
      const n = Number(h[2] ?? 1), m = Number(h[4] ?? 1);
      old = Number(h[1]) - (n ? 1 : 0);
      next = Number(h[3]) - (m ? 1 : 0);
      // Text omitted between hunks is unchanged on both sides. A new/deleted file has only one side.
      if (old < endOld || next < endNext || old - endOld !== next - endNext || !(n || m)
        || (kind === "added" && (old || n)) || (kind === "deleted" && (next || m))
        || (oldEof && (old !== endOld || n)) || (newEof && (next !== endNext || m))) return;
      endOld = old + n;
      endNext = next + m;
      if (!Number.isSafeInteger(endOld) || !Number.isSafeInteger(endNext)) return;
      changed = false;
      previous = "";
      rows.push({ text });
    } else if (text === "\\ No newline at end of file") {
      if (!previous) return;
      if (previous !== "+") oldEof = true;
      if (previous !== "-") newEof = true;
      previous = "";
      rows.push({ text });
    } else {
      const tag = text[0];
      if (tag !== " " && tag !== "+" && tag !== "-") return;
      const row: PatchLine = { text };
      if (tag !== "+") {
        if (oldEof || old >= endOld) return;
        row.before = ++old;
      }
      if (tag !== "-") {
        if (newEof || next >= endNext) return;
        row.after = ++next;
      }
      if (tag !== " ") changed = true;
      previous = tag;
      rows.push(row);
    }
  }
  return changed && old === endOld && next === endNext ? rows : undefined;
}
