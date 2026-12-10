// What the owner sees of a tab that Fronde opened: in the page, on the toolbar icon and in the
// popup.

export type Mark = "observe" | "act" | "paused";

export const LABELS: Record<Mark, string> = { observe: "Fronde observe", act: "Fronde agit", paused: "En pause" };
export const COLORS: Record<Mark, string> = { observe: "#2563eb", act: "#ea580c", paused: "#6b7280" };
export const GLYPHS: Record<Mark, string> = { observe: "●", act: "▶", paused: "II" };

/** Background to pill. `null` removes the pill. */
export type IndicatorMessage = { kind: "indicator"; mark: Mark | null };
/** Pill to background. */
export type PillMessage = { kind: "pill"; paused: boolean };

/** `allowed`: the person allowed the origin of the tab, so a recorded tab is really recorded. */
export function markOf(tab: { recorded: boolean; paused?: boolean }, acting: boolean, allowed: boolean): Mark | undefined {
  if (tab.paused) return "paused";
  if (acting) return "act";
  return tab.recorded && allowed ? "observe" : undefined;
}

/** The pause that a click on the pill asks for. A script of the page cannot make a trusted click. */
export function pillClick(event: { isTrusted: boolean }, mark: Mark): boolean | undefined {
  return event.isTrusted ? mark !== "paused" : undefined;
}
