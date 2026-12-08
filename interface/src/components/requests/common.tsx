// What the three kinds of cards share.

import type { ReactNode } from "react";
import type { RequestItem } from "../../model/chat";
import type { Send } from "../../page";
import type { Card as CardType } from "../../protocol/generated";
import { Badge, Button, CardFooter } from "../primitives";

export type CardProps<Kind extends CardType["kind"]> = {
  item: RequestItem;
  card: Extract<CardType, { kind: Kind }>;
  /** The socket is open: an answer can go out. */
  open: boolean;
  send: Send;
};

/** Full width on a phone, beside the conversation's margin from `sm:` up. */
export const CARD_CLASS = "w-full sm:max-w-[85%]";
export const BUTTON_CLASS = "w-full sm:w-auto";

/** What an asker other than Fronde's assistant is: its name must never read as Fronde's own. */
export function outside(server: boolean): string {
  return server ? "(serveur MCP)" : "(client MCP)";
}

export function ErrorLine({ children }: { children: ReactNode }) {
  return (
    <p role="alert" className="text-sm text-destructive">
      {children}
    </p>
  );
}

export function Note({ children }: { children: ReactNode }) {
  return (
    <p role="note" className="text-xs font-medium text-destructive">
      {children}
    </p>
  );
}

/** A closed card's end: how it ended, and who answered when it was someone else. */
export function ClosedFooter({ by, children }: { by: string | undefined; children: ReactNode }) {
  return (
    <CardFooter>
      {children}
      {by !== undefined && <span className="text-xs text-muted-foreground">par {by}</span>}
    </CardFooter>
  );
}

/** The decline and send buttons of a form or a secret card. */
export function AnswerButtons(props: {
  submit: string;
  disabled: boolean;
  onDecline: () => void;
  onSubmit: () => void;
}) {
  return (
    <CardFooter className="flex-col-reverse items-stretch sm:flex-row sm:items-center sm:justify-end">
      <Button variant="outline" className={BUTTON_CLASS} disabled={props.disabled} onClick={props.onDecline}>
        Refuser
      </Button>
      <Button className={BUTTON_CLASS} disabled={props.disabled} onClick={props.onSubmit}>
        {props.submit}
      </Button>
    </CardFooter>
  );
}

export function WideBadge({ children }: { children: ReactNode }) {
  return <Badge className="whitespace-normal">{children}</Badge>;
}
