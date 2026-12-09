import { useEffect, useState } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ArrowLeft } from "../components/icons";
import { ICON_LINK, PlaceLink } from "../components/PlaceLink";
import { MAIN_THREAD } from "../protocol/generated";

type Report = { id: string; title: string; at: string };
type Document = { report: Report; markdown: string };
type Result = { catalogue: Report[] } | { document: Document } | { error: string };

export function Documents({ id }: { id: string | undefined }) {
  // A new address starts a new request and clears the previous document.
  return <Reader key={id ?? "catalogue"} id={id} />;
}

function Reader({ id }: { id: string | undefined }) {
  const [result, setResult] = useState<Result>();
  useEffect(() => {
    const controller = new AbortController();
    const path = id === undefined ? "/auth/reports" : "/auth/reports/" + id;
    async function load() {
      const response = await fetch(path, { signal: controller.signal });
      if (response.redirected) {
        location.assign("/sign-in");
        return;
      }
      if (response.status === 404) {
        setResult({ error: "Document introuvable." });
        return;
      }
      if (!response.ok) throw new Error("Report request failed");
      if (id === undefined) {
        setResult({ catalogue: await response.json() as Report[] });
      } else {
        setResult({ document: await response.json() as Document });
      }
    }
    void load().catch(() => {
      if (!controller.signal.aborted) setResult({ error: "Impossible de charger les documents." });
    });
    return () => controller.abort();
  }, [id]);

  const document = result && "document" in result ? result.document : undefined;
  return (
    <div className="flex h-dvh flex-col">
      <header className="shrink-0 border-b pt-[env(safe-area-inset-top)]">
        <div className="mx-auto flex h-12 max-w-3xl items-center gap-1 px-4">
          <PlaceLink
            place={id === undefined ? { view: "thread", id: MAIN_THREAD } : { view: "documents" }}
            className={ICON_LINK}
            aria-label={id === undefined ? "Retour à la conversation" : "Retour aux documents"}
          >
            <ArrowLeft />
          </PlaceLink>
          <h1 className="min-w-0 truncate font-semibold">{document?.report.title ?? "Documents"}</h1>
        </div>
      </header>
      <main className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-3xl px-4 py-4">
          {!result && <p role="status">Chargement…</p>}
          {result && "error" in result && <p role="alert">{result.error}</p>}
          {result && "catalogue" in result && <Catalogue reports={result.catalogue} />}
          {document && <ReportBody markdown={document.markdown} />}
        </div>
      </main>
    </div>
  );
}

function Catalogue({ reports }: { reports: Report[] }) {
  if (reports.length === 0) return <p>Aucun document publié.</p>;
  return (
    <ul className="divide-y">
      {reports.map((report) => (
        <li key={report.id}>
          <PlaceLink
            place={{ view: "documents", id: report.id }}
            className="flex flex-wrap items-baseline justify-between gap-2 rounded-md px-2 py-3 hover:bg-muted"
          >
            <span className="min-w-0 wrap-break-word font-medium">{report.title}</span>
            <time className="text-sm text-muted-foreground" dateTime={report.at}>
              {new Intl.DateTimeFormat("fr", { dateStyle: "medium" }).format(new Date(report.at))}
            </time>
          </PlaceLink>
        </li>
      ))}
    </ul>
  );
}

function ReportBody({ markdown }: { markdown: string }) {
  return (
    <article className="report-markdown wrap-break-word">
      <Markdown
        skipHtml
        remarkPlugins={[remarkGfm]}
        components={{
          table: ({ children }) => (
            <div className="overflow-x-auto"><table>{children}</table></div>
          ),
          img: ({ src, alt, title }) =>
            src?.startsWith("https://")
              ? <img src={src} alt={alt} title={title} loading="lazy" referrerPolicy="no-referrer" />
              : <span>{alt}</span>,
        }}
      >
        {markdown}
      </Markdown>
    </article>
  );
}
