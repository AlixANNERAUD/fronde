// The agent asks to use a tool: what it would do, then one button per option it offers, labelled
// by kind, its own words for the option under the button. Its texts are shown as text, never
// markup; the server already capped them and replaced hidden characters.

import { useState } from "react";
import { PERMISSION_LABELS, TOOL_LABELS, type Outcome } from "../../protocol/generated";
import { Badge, Button, Card, CardContent, CardFooter, CardHeader, cn } from "../primitives";
import { BUTTON_CLASS, CARD_CLASS, ClosedFooter, ErrorLine, Note, WideBadge, type CardProps } from "./common";

/** How many lines of a permission's body show before the rest is folded away. */
const BODY_LINES = 6;
/**
 * A permission's texts read left to right, character after character: right-to-left letters
 * cannot reorder a command's arguments, whatever the agent wrote.
 */
const IN_ORDER = "[unicode-bidi:bidi-override]";

export function PermissionCard({ item, card, open, send }: CardProps<"permission">) {
  const [sent, setSent] = useState(false);
  const { id, outcome, refusal } = item;
  // Sent: wait for the server to close the card, unless it refused the answer.
  const disabled = !open || (sent && refusal === undefined);
  return (
    <Card className={CARD_CLASS}>
      <CardHeader>
        Fronde demande l'autorisation
        {card.tool && <Badge variant="outline">{TOOL_LABELS[card.tool]}</Badge>}
      </CardHeader>
      <CardContent>
        <p dir="ltr" className={cn("text-sm font-medium wrap-break-word", IN_ORDER)}>
          {card.title}
        </p>
        {card.body !== undefined && <Body body={card.body} />}
        {card.truncated && <Note>Texte tronqué : le milieu est omis, vérifie le début et la fin.</Note>}
        {card.replaced && <Note>Caractères cachés remplacés par �.</Note>}
        {outcome === null && refusal !== undefined && <ErrorLine>{refusal}</ErrorLine>}
      </CardContent>
      {outcome === null ? (
        <CardFooter className="flex-col items-stretch sm:flex-row sm:items-start sm:justify-end">
          {card.options.map((option) => (
            <div key={option.id} className="flex flex-col gap-1">
              <Button
                variant={option.kind.startsWith("allow") ? "default" : "outline"}
                className={BUTTON_CLASS}
                disabled={disabled}
                onClick={() => {
                  if (send({ type: "answer", id, response: { type: "permission", choice: option.id } })) {
                    setSent(true);
                  }
                }}
              >
                {PERMISSION_LABELS[option.kind]}
              </Button>
              {option.detail !== undefined && (
                <p className="max-w-xs text-xs wrap-break-word text-muted-foreground">« {option.detail} »</p>
              )}
            </div>
          ))}
        </CardFooter>
      ) : (
        <ClosedFooter by={item.by}>
          <Ended outcome={outcome} />
        </ClosedFooter>
      )}
    </Card>
  );
}

const PRE = cn(
  "max-h-96 overflow-auto rounded-md bg-muted p-2 font-mono text-xs whitespace-pre-wrap wrap-break-word",
  IN_ORDER,
);

/** What the tool would do, in monospace: its first lines, the rest folded away. */
function Body({ body }: { body: string }) {
  const lines = body.replace(/\n$/, "").split("\n");
  if (lines.length <= BODY_LINES) {
    return (
      <pre dir="ltr" className={PRE}>
        {body}
      </pre>
    );
  }
  return (
    <details className="group">
      <summary className="cursor-pointer list-none">
        {/* The first lines stand for the whole while folded; open, the whole replaces them. */}
        <pre dir="ltr" className={cn(PRE, "group-open:hidden")}>
          {`${lines.slice(0, BODY_LINES).join("\n")}\n…`}
        </pre>
        <span className="inline-flex min-h-11 items-center text-xs text-muted-foreground sm:min-h-0 sm:py-1">
          Afficher tout ({lines.length} lignes)
        </span>
      </summary>
      <pre dir="ltr" className={PRE}>
        {body}
      </pre>
    </details>
  );
}

/** The option chosen, or why none was. */
function Ended({ outcome }: { outcome: Outcome }) {
  switch (outcome.type) {
    case "answered":
      return <WideBadge>{outcome.summary}</WideBadge>;
    case "declined":
      return <Badge variant="destructive">Refusée</Badge>;
    // No answer means no: the agent was refused.
    case "expired":
      return <Badge variant="muted">Expirée, refusée</Badge>;
    case "cancelled":
      return <Badge variant="muted">Annulée</Badge>;
    case "saved":
      return <Badge>Répondu</Badge>;
  }
}
