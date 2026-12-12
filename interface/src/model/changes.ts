export type PatchLine = { text: string; before?: number; after?: number };

/** A unified patch without file headers. Context advances both counters, a marker neither. */
export function patchLines(patch: string): PatchLine[] {
  let before = 0;
  let after = 0;
  return patch.split("\n").filter(Boolean).map((text) => {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(text);
    if (hunk) {
      before = Number(hunk[1]);
      after = Number(hunk[2]);
    }
    switch (text[0]) {
      case "-": return { text, before: before++ };
      case "+": return { text, after: after++ };
      case " ": return { text, before: before++, after: after++ };
      default: return { text };
    }
  });
}
