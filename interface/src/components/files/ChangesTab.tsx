// Read the saved observations of a prompt, not the current contents of the checkout.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { isChangeHistory, isTurnFor, patchLines, type PatchLine } from "../../model/changes";
import type { Row } from "../../model/chat";
import { passage, readQuotes, type Passage } from "../../model/quote";
import type { ChangeSummary, FileChange, ThreadId, TurnChanges } from "../../protocol/generated";
import { Plus, RefreshCw } from "../icons";
import { ICON_LINK } from "../PlaceLink";
import { Alert, cn, Select, Spinner } from "../primitives";

type Props = {
  thread: ThreadId;
  logId: string;
  ready: () => boolean;
  rows: Row[];
  completed: number;
  onComment?: (quote: Passage) => void;
};

// A different turn or thread must never show the end of the last request.
function useReview<T>(url: string, version: string, ready: () => boolean, accepts: (value: unknown) => value is T) {
  const [result, setResult] = useState<{ key: string; data: T | number }>();
  const key = url + ":" + version;
  // A refresh or a late list response can start a turn read before the session redraws.
  const current = ready();
  useEffect(() => {
    if (!current || !ready()) return;
    const controller = new AbortController();
    void fetch(url, { signal: controller.signal })
      .then(async (response) => {
        if (response.status !== 200) return response.status;
        const value: unknown = await response.json();
        return accepts(value) ? value : 0;
      })
      .catch(() => 0)
      .then((data) => {
        if (!controller.signal.aborted) setResult({ key, data });
      });
    return () => controller.abort();
  }, [key, url, current, ready, accepts]);
  return current && result?.key === key ? result.data : undefined;
}

const NOTE = "p-3 text-sm text-muted-foreground";

// ChatView is keyed by thread and this tab by log generation. Keep only the explicit
// turn number during replay. Unmounting Review still discards the old list and patch.
export function ChangesTab(props: Props | { waiting: string }) {
  const [picked, pick] = useState<number>();
  if ("waiting" in props) return <p role="status" className={NOTE}>{props.waiting}</p>;
  return <Review {...props} picked={picked} pick={pick} />;
}

type Selection = { picked?: number; pick: (seq?: number) => void };

function Review({ thread, logId, ready, rows, completed, onComment, picked, pick }: Props & Selection) {
  const view = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const content = view.current;
    return () => {
      // If the focused diff disappears during replay, Escape must still reach the panel.
      if (content?.contains(document.activeElement)) content.closest<HTMLElement>('[role="tabpanel"]')?.focus();
    };
  }, []);
  const [refreshed, refresh] = useState(0);
  const base = "/ws/files/" + thread + "/changes";
  const stream = "?log_id=" + encodeURIComponent(logId);
  const version = completed + ":" + refreshed;
  const history = useReview(base + stream, version, ready, isChangeHistory);
  const turns = typeof history === "number" ? [] : history?.turns ?? [];
  const prompt = (seq: number) => {
    const item = rows.findLast((row) => row.seq === seq)?.item;
    if (item?.kind !== "user") return "";
    const text = passage(readQuotes(item.text)?.message ?? item.text).replace(/\s+/g, " ");
    const chars = Array.from(text);
    return text && " · " + chars.slice(0, 48).join("") + (chars.length > 48 ? "…" : "");
  };
  const selected = turns.find((turn) => turn.seq === picked) ?? turns[0];
  useEffect(() => {
    // Only a successful list can tell us the selected turn has left the history.
    if (typeof history === "object" && picked !== undefined && selected?.seq !== picked) pick(undefined);
  }, [history, selected, picked, pick]);
  return (
    <div ref={view} className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b p-2">
        {selected ? (
          <Select aria-label="Tour" value={selected.seq} onChange={(event) => {
            if (ready()) pick(Number(event.target.value));
          }}>
            {turns.map((turn) => (
              <option key={turn.seq} value={turn.seq}>
                Tour #{turn.seq}{prompt(turn.seq)} · {turn.files} fichier{turn.files > 1 ? "s" : ""} · +{turn.additions} −{turn.deletions}
              </option>
            ))}
          </Select>
        ) : <h2 className="min-w-0 flex-1 px-2 text-sm font-semibold">Par tour</h2>}
        <button type="button" aria-label="Actualiser" className={ICON_LINK} onClick={() => {
          if (ready()) refresh(refreshed + 1);
        }}>
          <RefreshCw />
        </button>
      </div>
      {history === undefined ? (
        <Loading />
      ) : history === 401 ? (
        <Alert>La revue nécessite une connexion du propriétaire.</Alert>
      ) : typeof history === "number" ? (
        <Alert>Impossible de lire les modifications.</Alert>
      ) : !history.project ? (
        <p className={NOTE}>Aucun projet Git associé à cette conversation.</p>
      ) : !selected ? (
        <p className={NOTE}>Aucun tour enregistré pour ce projet.</p>
      ) : (
        <Turn key={selected.seq} summary={selected} url={base + "/" + selected.seq + stream}
          version={version} ready={ready} onComment={onComment} />
      )}
    </div>
  );
}

function Loading() {
  return <p role="status" className={NOTE}><Spinner /><span className="sr-only">Chargement…</span></p>;
}

type Comment = Pick<Props, "onComment">;

function Turn({ summary, url, version, ready, onComment }: Comment & {
  summary: ChangeSummary; url: string; version: string; ready: () => boolean;
}) {
  const accepts = useCallback((value: unknown): value is TurnChanges => isTurnFor(value, summary), [summary]);
  const turn = useReview(url, version, ready, accepts);
  if (turn === undefined) return <Loading />;
  if (typeof turn === "number") return <Alert>Ce tour n’est pas disponible. Actualise la liste.</Alert>;
  return (
    <div className="min-h-0 flex-1 overflow-y-auto">
      <p className={NOTE}>
        Écarts observés pendant le tour, y compris les éventuelles modifications simultanées.
        {onComment && " Le bouton + cite une ligne dans ton brouillon."}
      </p>
      <Patch files={turn.files} partial={turn.partial} source={"tour #" + turn.seq} onComment={onComment} />
    </div>
  );
}

const LABELS = { added: "Ajout", deleted: "Suppression", modified: "Modification" };

export function Patch({ files, partial, source, onComment }: Comment & {
  files: FileChange[];
  partial: boolean;
  source: string;
}) {
  return (
    <>
      {partial && <p role="note" className="mx-3 mb-3 rounded-sm bg-muted p-2 text-sm">
        Vue incomplète : certains fichiers sont exclus ou dépassent les limites.
      </p>}
      {files.length === 0 && !partial && <p className={NOTE}>Aucune modification de texte à afficher.</p>}
      {files.map((file, index) => (
        <details key={file.path} open={index === 0} className="border-t">
          <summary className="cursor-pointer px-3 py-2 text-sm">
            <span className="font-mono wrap-anywhere" dir="ltr">{file.path}</span>{" "}
            <span className="text-xs text-muted-foreground">{LABELS[file.change]} · +{file.additions} −{file.deletions}</span>
          </summary>
          {file.patch ? (
            <div className="overflow-x-auto py-1 font-mono text-xs" dir="ltr">
              {patchLines(file.patch, file.change)?.map((line, at) => (
                <Line key={at} path={file.path} line={line} source={source} onComment={onComment} />
              ))}
            </div>
          ) : <p className={NOTE}>Fichier vide.</p>}
        </details>
      ))}
    </>
  );
}

function Line({ path, line: { before, after, text }, source, onComment }: Comment & {
  path: string;
  source: string;
  line: PatchLine;
}) {
  const added = text.startsWith("+");
  const deleted = text.startsWith("-");
  const number = after ?? before;
  const label = added ? "ajoutée" : deleted ? "supprimée" : "de contexte";
  const cite = () => onComment?.({
    text: passage("checkout/" + path + ":" + number + " (" + source + ", ligne " + label + ")\n" + text),
    prefix: "",
    suffix: "",
  });
  return (
    <div className={cn(
      "flex min-h-6 w-max min-w-full items-center",
      added && "bg-emerald-500/15",
      deleted && "bg-red-500/15",
      number === undefined && "bg-muted text-muted-foreground",
    )}>
      {number !== undefined && onComment && (
        <button
          type="button"
          className="flex size-11 shrink-0 items-center justify-center hover:bg-ring/20 focus-visible:bg-ring/30 md:size-6"
          aria-label={"Commenter la ligne " + label + " " + number + " de " + path}
          onClick={cite}
        >
          <Plus className="size-4" />
        </button>
      )}
      {number !== undefined && (
        <span aria-hidden="true" className="flex shrink-0 gap-1 pr-3 text-right text-muted-foreground select-none">
          <span className="w-10">{before}</span><span className="w-10">{after}</span>
        </span>
      )}
      <code className="px-1 whitespace-pre">{text}</code>
    </div>
  );
}
