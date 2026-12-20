export type Routine = {
  revision: string;
  version: number;
  title: string;
  left: string;
  right: string;
  matching: "exact" | "ignore_ascii_case";
};

type Report = {
  matched: [number, number][];
  left_only: number[];
  right_only: number[];
  ambiguous_left: number[];
  ambiguous_right: number[];
};

export type PreviewResult = Report | "missing" | "problem" | "failed";

/** A complete preview accounts for every submitted line exactly once on its own side. */
function isReport(value: unknown, leftCount: number, rightCount: number): value is Report {
  if (!value || typeof value !== "object") return false;
  const { matched, left_only, right_only, ambiguous_left, ambiguous_right } = value as Partial<Report>;
  if (!Array.isArray(matched) || matched.length > Math.min(leftCount, rightCount)
    || !matched.every(pair => Array.isArray(pair) && pair.length === 2)) return false;

  const covers = (side: 0 | 1, count: number, only: unknown, ambiguous: unknown) => {
    if (!Array.isArray(only) || !Array.isArray(ambiguous)
      || matched.length + only.length + ambiguous.length !== count) return false;
    const numbers = [...matched.map(pair => pair[side]), ...only, ...ambiguous];
    return numbers.every(n => Number.isInteger(n) && n >= 1 && n <= count) && new Set(numbers).size === count;
  };
  return covers(0, leftCount, left_only, ambiguous_left) && covers(1, rightCount, right_only, ambiguous_right);
}

/** Keep the references out of the URL and do not forward them to a redirect. */
export async function previewRoutine(revision: string, left: string, right: string, signal?: AbortSignal): Promise<PreviewResult> {
  const lines = (text: string) => text.replace(/\n$/, "").split("\n");
  const input = { revision, left: lines(left), right: lines(right) };
  try {
    const response = await fetch("/auth/settings/routines/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(input),
      redirect: "error",
      signal,
    });
    if (response.status === 200) {
      const report: unknown = await response.json();
      return isReport(report, input.left.length, input.right.length) ? report : "failed";
    }
    if (response.status === 404) return "missing";
    return response.status === 400 || response.status === 413 ? "problem" : "failed";
  } catch {
    return "failed";
  }
}
