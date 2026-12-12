import { useState, type FormEvent } from "react";
import { previewRoutine, type PreviewResult, type Routine } from "../model/routines";
import { Button, Select, Textarea } from "./primitives";

const labels = {
  fr: {
    title: "Routines", version: "Routine et version", run: "Simuler", busy: "Calcul…",
    hint: "Une référence par ligne, sans ligne vide ni secret. Aucune modification ni sauvegarde des listes.",
    exact: "Comparaison exacte", ignore_ascii_case: "Comparaison sans distinction de casse (A–Z)",
    matched: "Correspondances uniques", only: "Lignes sans correspondance",
    duplicate: "Lignes ambiguës", missing: "Cette version est indisponible. Recharge la page.",
    problem: "Vérifie les deux listes : 1 à 500 références courtes chacune, sans espace au bord.",
    failed: "Simulation impossible. Réessaie.",
  },
  en: {
    title: "Routines", version: "Routine and version", run: "Preview", busy: "Comparing…",
    hint: "One reference per line. No blank lines or secrets. Lists are not saved and nothing is changed.",
    exact: "Exact match", ignore_ascii_case: "Ignore letter case (A–Z)",
    matched: "Unique matches", only: "Unmatched lines",
    duplicate: "Ambiguous lines", missing: "This revision is unavailable. Reload the page.",
    problem: "Check both lists: 1 to 500 short references each, with no surrounding whitespace.",
    failed: "Preview failed. Try again.",
  },
};

export function Routines({ versions, language = "fr" }: { versions: Routine[]; language?: keyof typeof labels }) {
  const [selected, select] = useState(versions[0]?.revision);
  const routine = versions.find(v => v.revision === selected) ?? versions[0];
  const t = labels[language];
  if (!routine) return null;
  return (
    <section aria-label={t.title} className="flex flex-col gap-3">
      <h2 className="text-lg font-semibold">{t.title}</h2>
      <Select aria-label={t.version} value={routine.revision} onChange={event => select(event.target.value)}>
        {versions.map(v => (
          <option key={v.revision} value={v.revision}>{v.title} · v{v.version}</option>
        ))}
      </Select>
      {/* A new revision always starts with an empty form, including after a slow preview. */}
      <Preview key={routine.revision} routine={routine} t={t} />
    </section>
  );
}

function Preview({ routine, t }: { routine: Routine; t: typeof labels.fr }) {
  const [left, setLeft] = useState("");
  const [right, setRight] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<PreviewResult>();
  const report = typeof result === "object" ? result : undefined;

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (busy) return;
    setResult(undefined);
    setBusy(true);
    setResult(await previewRoutine(routine.revision, left, right));
    setBusy(false);
  }

  const field = (label: string, value: string, set: (text: string) => void) => (
    <label className="flex min-w-0 flex-col gap-1 wrap-anywhere">
      {label}
      <Textarea value={value} rows={4} disabled={busy} autoComplete="off" spellCheck={false}
        onChange={event => { setResult(undefined); set(event.target.value); }} />
    </label>
  );
  return (
    <form className="flex flex-col gap-3 text-sm" onSubmit={submit}>
      <p className="text-muted-foreground">{t[routine.matching]}. {t.hint}</p>
      <div className="grid gap-3 sm:grid-cols-2">
        {field(routine.left, left, setLeft)}
        {field(routine.right, right, setRight)}
      </div>
      <Button className="self-start" type="submit" disabled={busy || !left.trim() || !right.trim()}>
        {busy ? t.busy : t.run}
      </Button>
      {typeof result === "string" && <p role="alert" className="text-destructive">{t[result]}</p>}
      {report && (
        <div role="status" className="space-y-1 wrap-anywhere">
          <p className="font-medium">{t.matched} : {report.matched.length}</p>
          {report.matched.length > 0 && <p>{report.matched.map(([a, b]) => `${a} ↔ ${b}`).join(", ")}</p>}
          <p>{t.only}</p>
          <p>{routine.left} : {report.left_only.join(", ") || "∅"} · {routine.right} : {report.right_only.join(", ") || "∅"}</p>
          {(report.ambiguous_left.length > 0 || report.ambiguous_right.length > 0) && (
            <>
              <p>{t.duplicate}</p>
              <p>{routine.left} : {report.ambiguous_left.join(", ") || "∅"} · {routine.right} : {report.ambiguous_right.join(", ") || "∅"}</p>
            </>
          )}
        </div>
      )}
    </form>
  );
}
