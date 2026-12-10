// A turn's steps: its tool calls and thinking under one line that opens, and each step's detail.

import { useEffect, useState, type ReactNode } from "react";
import type { Row } from "../model/chat";
import { commandsLabel, fileName, workLabel, type Block, type ToolItem } from "../model/steps";
import { MAX_TURN_THOUGHT, TOOL_LABELS } from "../protocol/generated";
import { CodeBlock } from "./CodeBlock";
import { Check, ChevronRight, Wrench, X } from "./icons";
import { Markdown } from "./Markdown";
import { cn, Spinner } from "./primitives";

const LINE = "flex min-h-11 min-w-0 items-center gap-2 px-1 text-xs text-muted-foreground md:min-h-8";
const NESTED = "ml-2 flex min-w-0 flex-col gap-2 border-l pl-3";

/**
 * A line that opens what is under it, drawn only once open. It is open as `initially` says until
 * the reader chooses.
 */
function Disclosure({
  summary,
  initially = false,
  children,
}: {
  summary: ReactNode;
  initially?: boolean;
  children: () => ReactNode;
}) {
  const [choice, setChoice] = useState<boolean>();
  const open = choice ?? initially;
  return (
    <details open={open} className="group min-w-0">
      <summary
        className={cn(
          LINE,
          "cursor-pointer list-none rounded-sm outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50 [&::-webkit-details-marker]:hidden",
        )}
        // The state is React's: a `toggle` event would also report its own changes.
        onClick={(event) => {
          event.preventDefault();
          setChoice(!event.currentTarget.parentElement?.hasAttribute("open"));
        }}
      >
        {summary}
        <ChevronRight className={cn("size-3 shrink-0", open && "rotate-90")} />
      </summary>
      {open && children()}
    </details>
  );
}

type WorkProps = {
  block: Extract<Block, { type: "work" }>;
  /** Draws a row that is not a command of a group: the chat's own rows. */
  render: (row: Row) => ReactNode;
};

/** A turn's steps under « A travaillé 17 s », open while it runs. */
export function Work({ block, render }: WorkProps) {
  return (
    <Disclosure
      initially={block.live}
      summary={
        <>
          {block.live && <Spinner />}
          <WorkTime block={block} />
        </>
      }
    >
      {() => (
        <ol aria-label="Étapes" className={NESTED}>
          {block.steps.map((step) =>
            step.type === "row" ? (
              // The quote button of a message between two steps is placed in its item.
              <li key={step.row.key} data-seq={step.row.seq} className="relative min-w-0">
                {render(step.row)}
              </li>
            ) : (
              <li key={step.key} className="min-w-0">
                <Commands rows={step.rows} render={render} />
              </li>
            ),
          )}
        </ol>
      )}
    </Disclosure>
  );
}

/** Counts while the turn runs. */
function WorkTime({ block }: { block: Extract<Block, { type: "work" }> }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!block.live) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [block.live]);
  return <span className="min-w-0 truncate">{workLabel(block, now)}</span>;
}

function Commands({ rows, render }: { rows: Row[]; render: (row: Row) => ReactNode }) {
  const running = rows.some(({ item }) => item.kind === "tool" && item.status === "running");
  return (
    <Disclosure
      initially={running}
      summary={
        <>
          {running ? <Spinner /> : <Wrench className="size-4 shrink-0" />}
          <span className="min-w-0 truncate">{commandsLabel(rows)}</span>
        </>
      }
    >
      {() => (
        <ul className={NESTED}>
          {rows.map((row) => (
            <li key={row.key} className="min-w-0">
              {render(row)}
            </li>
          ))}
        </ul>
      )}
    </Disclosure>
  );
}

const ENDS: Record<ToolItem["status"], { shown: string; spoken: string }> = {
  running: { shown: "…", spoken: " (en cours)" },
  done: { shown: "", spoken: " (terminé)" },
  failed: { shown: " (échec)", spoken: "" },
  interrupted: { shown: " (interrompu)", spoken: "" },
};

/** A tool call on one line: a command as it was typed, a change with its files' names. */
export function ToolStep({ item }: { item: ToolItem }) {
  const { detail, status } = item;
  const kind = detail?.kind;
  const files = detail?.files ?? [];
  const command = kind === "execute" ? detail?.command : undefined;
  const changes = (kind === "edit" || kind === "delete" || kind === "move") && files.length > 0;
  const label = command
    ? (command.split("\n", 1)[0] ?? command)
    : changes
      ? `${TOOL_LABELS[kind]} : ${files.map((file) => fileName(file.path)).join(", ")}`
      : item.title || "Outil";
  const line = (
    <>
      {status === "running" && <Spinner />}
      {status === "done" && <Check className="size-4 shrink-0" />}
      {status === "failed" && <X className="size-4 shrink-0" />}
      {status === "interrupted" && <Wrench className="size-4 shrink-0" />}
      <span className={cn("min-w-0 truncate", command && "font-mono")}>{label}</span>
      {ENDS[status].shown && <span className="shrink-0">{ENDS[status].shown}</span>}
      {ENDS[status].spoken && <span className="sr-only">{ENDS[status].spoken}</span>}
    </>
  );
  const { output, exit } = detail ?? {};
  if (!command && output === undefined && exit === undefined && files.length === 0) {
    return <p className={LINE}>{line}</p>;
  }
  return (
    <Disclosure summary={line}>
      {() => (
        <div className={cn(NESTED, "text-xs text-muted-foreground")}>
          {files.length > 0 && (
            <ul aria-label="Fichiers">
              {files.map((file) => (
                <li key={file.path} className="font-mono wrap-anywhere">
                  {file.line === undefined ? file.path : `${file.path}:${file.line}`}
                </li>
              ))}
            </ul>
          )}
          {command && <Excerpt code={command} language="bash" />}
          {exit !== undefined && <p>Code de sortie : {exit}</p>}
          {output !== undefined && <Excerpt code={output} />}
        </div>
      )}
    </Disclosure>
  );
}

/** A command or what it printed: as long as the log keeps it, scrolled past a few lines. */
function Excerpt({ code, language }: { code: string; language?: string }) {
  return (
    <div className="min-w-0 [&_pre]:max-h-64 [&_pre]:overflow-auto">
      <CodeBlock code={code} language={language} />
    </div>
  );
}

export function Thought({ text, truncated }: { text: string; truncated: boolean }) {
  return (
    <Disclosure summary={<span>Réflexion</span>}>
      {() => (
        <div className={cn(NESTED, "text-sm leading-relaxed wrap-break-word text-muted-foreground")}>
          <Markdown text={text} />
          {truncated && (
            <p className="text-xs">
              Réflexion coupée : le journal en garde {MAX_TURN_THOUGHT.toLocaleString("fr-FR")} caractères par tour.
            </p>
          )}
        </div>
      )}
    </Disclosure>
  );
}
