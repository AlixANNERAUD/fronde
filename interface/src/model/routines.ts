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

/** Keep the references out of the URL and do not forward them to a redirect. */
export async function previewRoutine(revision: string, left: string, right: string): Promise<PreviewResult> {
  const lines = (text: string) => text.replace(/\n$/, "").split("\n");
  try {
    const response = await fetch("/auth/settings/routines/preview", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ revision, left: lines(left), right: lines(right) }),
      redirect: "error",
    });
    if (response.ok) return await response.json() as Report;
    if (response.status === 404) return "missing";
    return response.status === 400 || response.status === 413 ? "problem" : "failed";
  } catch {
    return "failed";
  }
}
