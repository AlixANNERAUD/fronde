// What the three kinds of cards share.

import type { ReactNode } from "react";
import type { RequestItem } from "../../model/chat";
import type { Send } from "../../page";
import type { Card as CardType } from "../../protocol/generated";
import { ExternalLink } from "../icons";
import { Badge, Button, buttonClass, CardFooter, cn } from "../primitives";

export type CardProps<Kind extends CardType["kind"]> = {
  item: RequestItem;
  card: Extract<CardType, { kind: Kind }>;
  /** The socket is open: an answer can go out. */
  open: boolean;
  send: Send;
};

/** A tray jump focuses the row, but only the card should be outlined on wide screens. */
export const CARD_CLASS =
  "w-full sm:max-w-[85%] group-focus/request:outline-2 group-focus/request:outline-offset-2 group-focus/request:outline-ring";
export const BUTTON_CLASS = "w-full sm:w-auto";

/**
 * The card links only to an HTTPS address with a host and no user information. A backslash
 * gets no link: browsers read it as `/`, so the button would name a host the page is not on.
 */
export function linkOf(url: string): { href: string; host: string } | undefined {
  if (!url.startsWith("https://") || /[\p{Cc}\p{White_Space}\\]/u.test(url)) return undefined;
  const host = url.slice("https://".length).split(/[/?#]/)[0] ?? "";
  return host === "" || host.includes("@") ? undefined : { href: url, host };
}

export function RequestPageLink({ url }: { url: string | undefined }) {
  const link = url === undefined ? undefined : linkOf(url);
  if (!link) return null;
  return (
    <a
      href={link.href}
      target="_blank"
      rel="noopener noreferrer"
      className={buttonClass({ variant: "outline", className: BUTTON_CLASS })}
    >
      <ExternalLink />
      Ouvrir {link.host}
    </a>
  );
}

/**
 * A request's texts read left to right, character after character: right-to-left letters
 * cannot reorder a command's arguments or a proposal's lines, whatever the agent wrote.
 */
export const IN_ORDER = "[unicode-bidi:bidi-override]";

export const PRE = cn(
  "max-h-96 overflow-auto rounded-md bg-muted p-2 font-mono text-xs whitespace-pre-wrap wrap-break-word",
  IN_ORDER,
);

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
