// One line or bubble of the chat.

import { memo, type ReactNode } from "react";
import { carriesLine, type Item, type PermissionStatus, type ToolStatus } from "../model/chat";
import { readQuotes } from "../model/quote";
import type { Send } from "../page";
import type { Attachment, ThreadId, TurnOutcome } from "../protocol/generated";
import { SentFiles } from "./Files";
import { Check, FileText, Wrench, X } from "./icons";
import { Markdown } from "./Markdown";
import { PlaceLink } from "./PlaceLink";
import { Badge, Card, CardContent, CardFooter, CardHeader, cn, Spinner } from "./primitives";
import { RequestCard } from "./requests/RequestCard";

type Props = {
  item: Item;
  open: boolean;
  send: Send;
  /** The simple mode says nothing of sub-agents. */
  simple?: boolean;
};

export const RowView = memo(function RowView({ item, open, send, simple = false }: Props) {
  switch (item.kind) {
    case "user":
      return <UserBubble text={item.text} by={item.by} attachments={item.attachments} />;
    case "assistant":
      return <AssistantBubble text={item.text} />;
    case "tool":
      return <ToolLine title={item.title} status={item.status} />;
    case "permission":
      return <OldPermissionCard title={item.title} status={item.status} />;
    case "notice":
      return <NoticeLine text={(simple && item.plain) || item.text} />;
    case "team_result":
      return (
        <div className="flex flex-col gap-3">
          {item.replacement !== undefined && <AssistantBubble text={item.replacement} />}
          <NoticeLine text={item.status} />
        </div>
      );
    case "child_ended":
      return <ChildEndedLine thread={item.thread} title={item.title} outcome={item.outcome} />;
    case "report":
      return (
        <PlaceLink
          place={{ view: "documents", id: item.id }}
          className="flex w-fit max-w-full items-center gap-2 rounded-md border px-3 py-2 text-sm underline-offset-2 hover:underline"
        >
          <FileText />
          <span className="wrap-break-word">{item.title}</span>
        </PlaceLink>
      );
    case "request":
      return (
        <div className="flex flex-col gap-1">
          {/* A turn a sub-agent's result started follows text the owner did not write. */}
          {!simple && item.wokenBy && (
            <p className="px-1 text-xs wrap-break-word text-muted-foreground">
              Tour lancé par le résultat du sous-agent « {item.wokenBy.title} » (#{item.wokenBy.thread})
            </p>
          )}
          {!simple && item.carries > 0 && (
            <p className="px-1 text-xs wrap-break-word text-muted-foreground">{carriesLine(item.carries)}</p>
          )}
          <RequestCard item={item} open={open} send={send} />
        </div>
      );
  }
});

export function UserBubble({
  text,
  by,
  attachments,
}: {
  text: string;
  by: string | undefined;
  attachments?: Attachment[];
}) {
  const files = attachments ?? [];
  return (
    <div className="flex flex-col items-end gap-1">
      {/* A sub-agent's task, written by its parent thread. */}
      {by !== undefined && <p className="text-xs text-muted-foreground">Écrit par {by}</p>}
      {files.length > 0 && <SentFiles files={files} />}
      {/* A message of files alone has no bubble. */}
      {(text !== "" || files.length === 0) && (
        <Bubble className="bg-primary text-primary-foreground">
          {/* The owner's words show as typed; an agent wrote the others. */}
          {by === undefined ? <OwnerText text={text} /> : <Markdown text={text} />}
        </Bubble>
      )}
    </div>
  );
}

/** The owner's words, as typed; the quotes the message carries show above them. */
function OwnerText({ text }: { text: string }) {
  const read = readQuotes(text);
  if (!read) return <span className="whitespace-pre-wrap">{text}</span>;
  return (
    <>
      {read.quotes.map((quote) => (
        <div key={quote.id} className="my-1">
          <blockquote className="border-s-3 border-current/40 ps-2 whitespace-pre-wrap">{quote.text}</blockquote>
          {quote.comment !== undefined && <p className="ps-3 pt-1 whitespace-pre-wrap opacity-70">{quote.comment}</p>}
        </div>
      ))}
      {read.message !== "" && <span className="whitespace-pre-wrap">{read.message}</span>}
    </>
  );
}

function AssistantBubble({ text }: { text: string }) {
  // Wider than the owner's bubble: a table or a code block needs the room on a phone.
  return (
    <Bubble quotable className="max-w-full self-start bg-muted sm:max-w-[85%]">
      <Markdown text={text} />
    </Bubble>
  );
}

function NoticeLine({ text }: { text: string }) {
  return <p className="px-4 text-center text-xs text-muted-foreground">{text}</p>;
}

/** `quotable`: a selection inside it may be quoted. */
function Bubble({ className, quotable, children }: { className: string; quotable?: boolean; children: ReactNode }) {
  return (
    <div data-quotable={quotable || undefined} className={cn("w-fit max-w-[80%] rounded-xl px-3 py-2 text-sm leading-relaxed wrap-break-word", className)}>
      {children}
    </div>
  );
}

const TOOL_ENDS: Record<ToolStatus, string> = {
  running: "…",
  done: "",
  failed: " (échec)",
  interrupted: " (interrompu)",
};

function ToolLine({ title, status }: { title: string; status: ToolStatus }) {
  return (
    <p className="flex items-center gap-2 px-1 text-xs text-muted-foreground">
      {status === "running" && <Spinner />}
      {status === "done" && <Check className="size-4 shrink-0" />}
      {status === "failed" && <X className="size-4 shrink-0" />}
      {status === "interrupted" && <Wrench className="size-4 shrink-0" />}
      <span className="min-w-0 truncate">{(title || "Outil") + TOOL_ENDS[status]}</span>
    </p>
  );
}

const CHILD_ENDS: Record<TurnOutcome, string> = {
  archived: "Sous-agent archivé",
  done: "Sous-agent terminé",
  cancelled: "Sous-agent terminé (interrompu)",
  refused: "Sous-agent terminé (refus)",
  limit: "Sous-agent terminé (limite atteinte)",
  error: "Sous-agent terminé (échec)",
};

/** A sub-agent's result woke the thread: a line linking to the sub-agent's thread. */
function ChildEndedLine({ thread, title, outcome }: { thread: ThreadId; title: string; outcome: TurnOutcome }) {
  return (
    <p className="flex items-center justify-center gap-1 px-4 text-xs text-muted-foreground">
      <span className="shrink-0">{CHILD_ENDS[outcome]} :</span>
      <PlaceLink
        place={{ view: "thread", id: thread }}
        className="min-w-0 truncate rounded-sm underline underline-offset-2 outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50"
      >
        {title}
      </PlaceLink>
    </p>
  );
}

/**
 * A permission request from before permissions were request cards, as an old log shows it. It
 * cannot be answered any more.
 */
function OldPermissionCard({ title, status }: { title: string; status: PermissionStatus }) {
  return (
    <Card className="max-w-[85%]">
      <CardHeader>Fronde demande l'autorisation</CardHeader>
      <CardContent>
        <p className="text-sm wrap-break-word">{title}</p>
      </CardContent>
      <CardFooter>
        {status === "allowed" && <Badge>Autorisé</Badge>}
        {status === "refused" && <Badge variant="destructive">Refusé</Badge>}
        {(status === "open" || status === "expired") && <Badge variant="muted">Expirée</Badge>}
      </CardFooter>
    </Card>
  );
}
