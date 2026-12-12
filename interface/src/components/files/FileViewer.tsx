// One file of a thread's working folder. The node says what its bytes are: an image shows as
// one, Markdown is rendered, text and code show in CodeMirror, anything else is a download.
// HTML and SVG are text: nothing the agent wrote runs.

import { lazy, Suspense, useEffect, useState, type ReactNode, type RefObject } from "react";
import { useLanguage } from "../../Language";
import { fileUrl, type Folder } from "../../model/folder";
import { nameOf, parentOf } from "../../model/paths";
import { Markdown } from "../Markdown";
import { Button, Spinner } from "../primitives";

// A node updated since the page loaded no longer has the page's chunks: the text shows plain.
const CodeViewer = lazy(() =>
  import("./CodeViewer").catch(() => ({
    default: ({ text }: { text: string; name: string }) => (
      <pre className="h-full overflow-auto p-3 text-xs whitespace-pre-wrap">{text}</pre>
    ),
  })),
);
const CsvTable = lazy(() =>
  import("./CsvTable").catch(() => ({
    default: ({ fallback }: { text: string; fallback: ReactNode }) => fallback,
  })),
);

/** Rendering a very large Markdown file would stall the page: its source shows. */
const LONGEST_RENDERED = 500_000;

type Loaded =
  | { kind: "image" }
  | { kind: "text"; text: string }
  | { kind: "binary" }
  | { kind: "failed"; status: number };

async function load(url: string, signal: AbortSignal): Promise<Loaded> {
  const response = await fetch(url, { signal });
  if (!response.ok) return { kind: "failed", status: response.status };
  const type = response.headers.get("content-type") ?? "";
  if (type.startsWith("text/plain")) return { kind: "text", text: await response.text() };
  // The page asks for an image by its address: these bytes are not needed.
  await response.body?.cancel();
  return { kind: type.startsWith("image/") ? "image" : "binary" };
}

const FAILURES: Record<number, string> = {
  401: "Reconnecte-toi pour voir le fichier.",
  403: "Ce fichier ne peut pas être ouvert (lien vers l’extérieur ou fichier spécial).",
  404: "Fichier introuvable.",
  413: "Fichier trop volumineux pour l’aperçu : télécharge-le.",
};

type Props = { folder: Folder; path: string; focusFrom: RefObject<HTMLElement | null>; ready?: () => boolean };

export function FileViewer({ folder, path, focusFrom, ready }: Props) {
  const { t } = useLanguage();
  const [loaded, setLoaded] = useState<Loaded>();
  const [source, setSource] = useState(false);
  const url = fileUrl(folder.thread, path);
  useEffect(() => {
    // A resumed file tab keeps its snapshot. Refresh and path changes remount the viewer.
    if (loaded || (ready && !ready())) return;
    const controller = new AbortController();
    const show = (result: Loaded) => {
      if (!controller.signal.aborted && (!ready || ready())) setLoaded(result);
    };
    load(url, controller.signal).then(show, () => show({ kind: "failed", status: 0 }));
    return () => controller.abort();
  }, [url, loaded, ready]);

  const name = nameOf(path);
  const waiting = (
    <p role="status" className="flex items-center gap-2 p-4 text-sm text-muted-foreground">
      <Spinner />
      {t.loading}
    </p>
  );
  if (!loaded) return waiting;
  if (loaded.kind === "failed" || loaded.kind === "binary") {
    return (
      <div className="flex flex-col items-start gap-3 p-4 text-sm">
        <p role="status">
          {loaded.kind === "binary"
            ? "Pas d’aperçu pour ce type de fichier."
            : (FAILURES[loaded.status] ?? "Impossible de lire le fichier.")}
        </p>
        {(loaded.kind === "binary" || loaded.status === 413) && (
          <a href={fileUrl(folder.thread, path, true)} download={name} className="underline underline-offset-2">
            Télécharger {name}
          </a>
        )}
      </div>
    );
  }
  if (loaded.kind === "image") {
    return (
      <div className="h-full overflow-auto p-3">
        <img src={url} alt={name} className="mx-auto max-w-full" />
      </div>
    );
  }

  const markdown = /\.(md|markdown)$/i.test(name) && loaded.text.length <= LONGEST_RENDERED;
  const table = /\.(csv|tsv)$/i.test(name);
  const code = <CodeViewer text={loaded.text} name={name} focusFrom={focusFrom} />;
  return (
    <div className="flex h-full min-h-0 flex-col">
      {(markdown || table) && (
        <div role="group" aria-label={t.display} className="flex shrink-0 gap-1 border-b px-2 py-1">
          {[false, true].map((raw) => (
            <Button
              key={String(raw)}
              variant={source === raw ? "outline" : "ghost"}
              size="small"
              aria-pressed={source === raw}
              onClick={() => {
                if (raw && !source) focusFrom.current?.focus();
                setSource(raw);
              }}
            >
              {raw ? "Source" : t.preview}
            </Button>
          ))}
        </div>
      )}
      <div className="min-h-0 flex-1">
        <Suspense fallback={waiting}>
          {markdown && !source ? (
            <div className="h-full overflow-auto p-4 text-sm">
              <Markdown text={loaded.text} base={parentOf(path)} />
            </div>
          ) : table && !source ? (
            <CsvTable text={loaded.text} fallback={code} />
          ) : (
            code
          )}
        </Suspense>
      </div>
    </div>
  );
}
