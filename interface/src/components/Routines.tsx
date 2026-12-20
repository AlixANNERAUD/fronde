import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { previewRoutine, type PreviewResult, type Routine } from "../model/routines";
import { Clock, Play, Square } from "./icons";
import { Badge, Button, Select, Textarea } from "./primitives";
import { SettingsSection } from "./SettingsSection";

const labels = {
  fr: {
    title: "Routines", version: "Routine et version", run: "Simuler", busy: "Calcul…", stop: "Ne plus attendre",
    hint: "Une référence par ligne, sans ligne vide ni secret. Aucune modification ni sauvegarde des listes.",
    exact: "Comparaison exacte", ignore_ascii_case: "Comparaison sans distinction de casse (A–Z)",
    preview: "Simulation uniquement", review: "Lignes à examiner", lines: "Numéros de ligne", colon: " : ",
    scope: "Seule la règle a été approuvée. Aucune modification n’a été appliquée ni vérifiée.",
    matched: "Correspondances uniques", only: "Lignes sans correspondance",
    duplicate: "Lignes ambiguës", missing: "Cette version est indisponible. Recharge la page.",
    compactVersion: (version: number) => `v${version} dispo`,
    newer: (version: number) => `Dernière version enregistrée de cette règle : v${version}. Changer de version efface les deux listes.`,
    problem: "Vérifie les deux listes : 1 à 500 références courtes chacune, sans espace au bord.",
    noResult: (version: number) => `Règle v${version} : aucun résultat de simulation disponible.`,
    failed: "Tu peux relancer la simulation.",
  },
  en: {
    title: "Routines", version: "Routine and version", run: "Preview", busy: "Comparing…", stop: "Stop waiting",
    hint: "One reference per line. No blank lines or secrets. Lists are not saved and nothing is changed.",
    exact: "Exact match", ignore_ascii_case: "Ignore letter case (A–Z)",
    preview: "Preview only", review: "Lines to review", lines: "Line numbers", colon: ": ",
    scope: "Only the rule was approved. No changes were applied or verified.",
    matched: "Unique matches", only: "Unmatched lines",
    duplicate: "Ambiguous lines", missing: "This revision is unavailable. Reload the page.",
    compactVersion: (version: number) => `v${version} is newer`,
    newer: (version: number) => `Latest saved version of this rule: v${version}. Switching versions clears both lists.`,
    problem: "Check both lists: 1 to 500 short references each, with no surrounding whitespace.",
    noResult: (version: number) => `Rule v${version}: no preview result available.`,
    failed: "You can try the preview again.",
  },
};

export function Routines({ versions, language = "fr" }: { versions: Routine[]; language?: keyof typeof labels }) {
  const noticeId = useId();
  const [selected, select] = useState(versions[0]?.revision);
  const routine = versions.find(v => v.revision === selected) ?? versions[0];
  const t = labels[language];
  if (!routine) return null;
  const latest = versions.reduce((n, v) => v.title === routine.title ? Math.max(n, v.version) : n, routine.version);
  const notice = latest > routine.version ? t.newer(latest) : undefined;
  return (
    <SettingsSection title={t.title} groupClassName="@container/routine">
      <Select aria-label={t.version} aria-describedby={notice ? noticeId : undefined}
        value={routine.revision} onChange={event => select(event.target.value)}>
        {versions.map(v => (
          <option key={v.revision} value={v.revision}>{v.title} · v{v.version}</option>
        ))}
      </Select>
      <p aria-live="polite" aria-atomic="true" className="text-sm wrap-anywhere text-muted-foreground empty:sr-only @max-[150px]/routine:px-1!">
        {notice && <>
          <span id={noticeId} className="@max-[150px]/routine:sr-only">{notice}</span>
          <span aria-hidden="true" title={notice} className="hidden @max-[150px]/routine:inline">{t.compactVersion(latest)}</span>
        </>}
      </p>
      {/* A new revision always starts with an empty form, including after a slow preview. */}
      <Preview key={routine.revision} routine={routine} t={t} />
    </SettingsSection>
  );
}

function Preview({ routine, t }: { routine: Routine; t: typeof labels.fr }) {
  const [left, setLeft] = useState("");
  const [right, setRight] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<PreviewResult>();
  const pending = useRef<AbortController | null>(null);
  const previewButton = useRef<HTMLButtonElement>(null);
  const stopButton = useRef<HTMLButtonElement>(null);
  const spaceAction = useRef<EventTarget | null>(null);
  useEffect(() => () => pending.current?.abort(), []);

  function finish() {
    spaceAction.current = null;
    if (document.activeElement === stopButton.current) previewButton.current?.focus();
    pending.current = null;
    setBusy(false);
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (pending.current) return;
    spaceAction.current = null;
    const request = new AbortController();
    pending.current = request;
    setResult(undefined);
    setBusy(true);
    const reply = await previewRoutine(routine.revision, left, right, request.signal);
    // A reply already in flight must not replace the next attempt's state.
    if (request.signal.aborted) return;
    setResult(reply);
    finish();
  }

  const field = (label: string, value: string, set: (text: string) => void) => (
    <label className="flex min-w-0 flex-col gap-1 wrap-anywhere">
      {label}
      <Textarea value={value} rows={4} disabled={busy} autoComplete="off" spellCheck={false}
        onChange={event => { setResult(undefined); set(event.target.value); }} />
    </label>
  );
  const action = (text: string, Icon: typeof Play) => <>
    <Icon className="hidden @max-[150px]/routine:block" />
    <span className="@max-[150px]/routine:sr-only">{text}</span>
  </>;
  return (
    <form className="flex flex-col gap-3 text-sm" onSubmit={submit}>
      <p className="text-muted-foreground">{t[routine.matching]}. {t.hint}</p>
      <div className="grid gap-3 sm:grid-cols-2">
        {field(routine.left, left, setLeft)}
        {field(routine.right, right, setRight)}
      </div>
      <div className="flex flex-wrap gap-2 @max-[150px]/routine:[&>button]:px-1!"
        onKeyDown={event => {
          // A held Enter or the release of Space must not activate a newly enabled action.
          if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
          else if (event.key === " ") spaceAction.current = event.target;
        }}
        onKeyUp={event => {
          if (event.key !== " ") return;
          if (spaceAction.current !== event.target) event.preventDefault();
          spaceAction.current = null;
        }}
        onBlur={() => { spaceAction.current = null; }}>
        <Button ref={previewButton} type="submit" title={busy ? t.busy : t.run} disabled={!left.trim() || !right.trim()}
          aria-disabled={busy || undefined} className="aria-disabled:opacity-50">
          {busy ? action(t.busy, Clock) : action(t.run, Play)}
        </Button>
        {busy && <Button ref={stopButton} type="button" variant="outline" title={t.stop}
          onClick={() => { pending.current?.abort(); finish(); }}>
          {action(t.stop, Square)}
        </Button>}
      </div>
      {typeof result === "string" && (
        <p role="alert" className="text-destructive">
          <strong className="font-medium">{t.noResult(routine.version)}</strong>{" "}{t[result]}
        </p>
      )}
      {result && typeof result === "object" && <PreviewReport report={result} routine={routine} t={t} />}
    </form>
  );
}

function PreviewReport({ report, routine, t }: {
  report: Exclude<PreviewResult, string>; routine: Routine; t: typeof labels.fr;
}) {
  const review = report.left_only.length + report.right_only.length
    + report.ambiguous_left.length + report.ambiguous_right.length;
  const lines = (label: string, left: number[], right: number[]) => (left.length > 0 || right.length > 0) && (
    <div>
      <p className="font-medium">{label}</p>
      <p>{routine.left}{t.colon}{left.join(", ") || "∅"} · {routine.right}{t.colon}{right.join(", ") || "∅"}</p>
    </div>
  );
  return (
    <div className="space-y-2 rounded-lg border px-3 pt-3 wrap-anywhere">
      <div role="status" className="space-y-2">
        <p className="flex flex-wrap items-center gap-2 font-medium">
          <Badge variant="secondary">{t.preview}</Badge>
          <span>{routine.title} · v{routine.version}</span>
        </p>
        <p className="text-muted-foreground">{t.scope}</p>
        <p className="flex flex-wrap gap-x-4 font-medium tabular-nums">
          <span>{t.matched}{t.colon}{report.matched.length}</span>
          <span>{t.review}{t.colon}{review}</span>
        </p>
      </div>
      <details className="space-y-2 border-t open:pb-3">
        <summary className="cursor-pointer py-3 font-medium md:py-2">{t.lines}</summary>
        {lines(t.only, report.left_only, report.right_only)}
        {lines(t.duplicate, report.ambiguous_left, report.ambiguous_right)}
        {report.matched.length > 0 && (
          <div>
            <p className="font-medium">{t.matched}</p>
            <p>{report.matched.map(([a, b]) => `${a} ↔ ${b}`).join(", ")}</p>
          </div>
        )}
      </details>
    </div>
  );
}
