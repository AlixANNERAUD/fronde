// Plain node keys only. Leave reserved keys (D2's d2ast/keywords.go), grouped
// connections and repeated edges to a full D2 renderer, not an approximation.
const reserved = new Set([
  "label", "shape", "icon", "constraint", "tooltip", "annotation", "link", "near", "width", "height",
  "direction", "top", "left", "class", "vars", "style", "classes", "opacity", "stroke", "fill", "animated",
  "font", "bold", "italic", "underline", "shadow", "multiple", "filled", "layers", "scenarios", "steps",
]);
// Stick to simple French and English keys: other Unicode case folds can
// disagree with D2's key equality (for instance S and the long s).
const name = /^[ \t]*([a-zà-öø-ÿœ][a-zà-öø-ÿœ0-9_]{0,31})[ \t]*$/i;

export type FanOut = { root: string; leaves: string[] };

export function d2FanOut(code: string): FanOut | undefined {
  if (code.length > 4096) return;
  const lines = code.split(/\r?\n/);
  if (lines.length > 32) return;
  let root: string | undefined;
  const leaves: string[] = [];
  const seen = new Set<string>();
  for (const line of lines) {
    if (/^[ \t]*$/.test(line)) continue;
    const [left, right, extra] = line.split("->");
    if (!left || !right || extra !== undefined || leaves.length === 16) return;
    const from = name.exec(left)?.[1];
    const to = name.exec(right)?.[1];
    if (!from || !to) return;
    if (root === undefined) {
      root = from;
      if (reserved.has(root.toLowerCase())) return;
      seen.add(root.toLowerCase());
    }
    const key = to.toLowerCase();
    if (from !== root || reserved.has(key) || seen.has(key)) return;
    seen.add(key);
    leaves.push(to);
  }
  return root && leaves.length >= 2 ? { root, leaves } : undefined;
}
