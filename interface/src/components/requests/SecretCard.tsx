// One secret, typed in a masked box and never shown again.

import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { check } from "../../protocol/check";
import type { Keep, KeyPlace, Outcome, Remember, Response } from "../../protocol/generated";
import { ExternalLink, KeyRound } from "../icons";
import { Badge, buttonClass, Card, CardContent, CardHeader } from "../primitives";
import {
  AnswerButtons,
  BUTTON_CLASS,
  CARD_CLASS,
  ClosedFooter,
  ErrorLine,
  outside,
  WideBadge,
  type CardProps,
} from "./common";
import { SecretBox } from "./SecretBox";

/**
 * The page a secret card links to and the host its button names, for an https address only:
 * anything else (another scheme, a user before the host) gets no link, whatever the server let
 * through.
 */
export function linkOf(url: string): { href: string; host: string } | undefined {
  if (!url.startsWith("https://") || /[\p{Cc}\p{White_Space}]/u.test(url)) return undefined;
  const host = url.slice("https://".length).split(/[/?#]/)[0] ?? "";
  return host === "" || host.includes("@") ? undefined : { href: url, host };
}

export function SecretCard(props: CardProps<"secret">) {
  const { item, card } = props;
  const title =
    item.from === undefined
      ? "Secret demandé par Fronde"
      : `Secret demandé par « ${item.from} » ${outside(item.server)}`;
  const header = (
    <CardHeader>
      <KeyRound className="size-4" />
      {title}
    </CardHeader>
  );
  if (item.outcome === null) return <OpenSecretCard {...props} header={header} />;
  return (
    <Card className={CARD_CLASS}>
      {header}
      <CardContent>
        <p className="text-sm wrap-break-word text-muted-foreground">{card.label}</p>
      </CardContent>
      <ClosedFooter by={item.by}>
        <Ended outcome={item.outcome} remember={card.remember} />
      </ClosedFooter>
    </Card>
  );
}

function OpenSecretCard({ item, card, open, send, header }: CardProps<"secret"> & { header: ReactNode }) {
  const box = useRef<HTMLInputElement>(null);
  const [keep, setKeep] = useState(false);
  const [invalid, setInvalid] = useState<string>();
  const [sent, setSent] = useState(false);
  const { id, refusal } = item;
  const { remember } = card;
  const disabled = !open || (sent && refusal === undefined);
  const link = card.url === undefined ? undefined : linkOf(card.url);

  const empty = () => {
    if (box.current) box.current.value = "";
  };
  // The box keeps what was typed until the answer went out, and is emptied then: not kept in the
  // page, not even to send again, so a refused answer is typed anew. One that did not go out
  // stays in the box.
  const answer = (response: Response) => {
    if (send({ type: "answer", id, response })) {
      setInvalid(undefined);
      setSent(true);
      empty();
    } else {
      setInvalid("Connexion perdue, réessaie.");
    }
  };
  const submit = () => {
    // A secret is kept for good only where the asker offered it.
    const kept: Keep = remember && keep ? "stored" : "conversation";
    const response: Response = { type: "secret", value: box.current?.value ?? "", keep: kept };
    const error = check(card, response);
    if (error) setInvalid(error.message);
    else answer(response);
  };
  const keys = (event: KeyboardEvent) => {
    if (event.key !== "Enter" || event.nativeEvent.isComposing || disabled) return;
    event.preventDefault();
    submit();
  };
  const error = invalid ?? refusal;
  return (
    <Card className={CARD_CLASS}>
      {header}
      <CardContent className="gap-4">
        <p className="text-sm whitespace-pre-wrap wrap-break-word">{card.reason}</p>
        {link && (
          <a
            href={link.href}
            target="_blank"
            rel="noopener noreferrer"
            className={buttonClass({ variant: "outline", className: BUTTON_CLASS })}
          >
            <ExternalLink />
            Ouvrir {link.host}
          </a>
        )}
        <div className="flex flex-col gap-2" onKeyDown={keys}>
          <label htmlFor={`r${id}-secret`} className="text-sm font-medium wrap-break-word">
            {card.label}
          </label>
          <SecretBox id={`r${id}-secret`} ref={box} placeholder={card.placeholder} disabled={disabled} />
          <p className="text-sm wrap-break-word text-muted-foreground">
            {remember && keep
              ? `Scellé sous le nom « ${remember.name} », envoyé seulement à ${remember.origin}.`
              : "Pour cette conversation seulement, jamais montré à l'agent."}
          </p>
        </div>
        {remember && (
          <label className="flex min-h-11 w-full items-center gap-3 rounded-md border p-3 has-checked:bg-primary/5">
            <input
              type="checkbox"
              className="size-4 shrink-0 accent-primary"
              aria-label={`Garder pour ${remember.origin}`}
              checked={keep}
              disabled={disabled}
              onChange={(event) => setKeep(event.target.checked)}
            />
            <span className="flex min-w-0 flex-col gap-1 text-sm">
              <span className="font-medium wrap-break-word">Garder pour {remember.origin}</span>
              {remember.replaces && (
                <span className="wrap-break-word text-muted-foreground">
                  Remplace le secret « {remember.name} » déjà gardé pour {remember.origin}
                </span>
              )}
            </span>
          </label>
        )}
        {error !== undefined && <ErrorLine>{error}</ErrorLine>}
      </CardContent>
      <AnswerButtons
        submit="Enregistrer"
        disabled={disabled}
        onDecline={() => {
          empty();
          answer({ type: "decline" });
        }}
        onSubmit={submit}
      />
    </Card>
  );
}

/** Where a new master key was made, in a word. */
const KEY_PLACES: Record<KeyPlace, string> = {
  keychain: "trousseau",
  file: "fichier",
  systemd: "identifiant systemd",
};

/** How a secret card ended. Never the secret. */
function Ended({ outcome, remember }: { outcome: Outcome; remember: Remember | undefined }) {
  switch (outcome.type) {
    case "saved":
      if (outcome.kept === "conversation") {
        return <WideBadge>Enregistré, jamais montré à l'agent</WideBadge>;
      }
      return (
        <>
          <WideBadge>{remember ? `Gardé pour ${remember.origin}` : "Gardé"}</WideBadge>
          {/* The first secret kept made the master key: the owner learns where, to back it up. */}
          {outcome.new_key && (
            <span className="text-xs text-muted-foreground">
              clé maîtresse créée : {KEY_PLACES[outcome.new_key]}
            </span>
          )}
        </>
      );
    case "answered":
      return <Badge>Répondu</Badge>;
    case "declined":
      return <Badge variant="destructive">Refusé</Badge>;
    case "expired":
      return <Badge variant="muted">Expirée</Badge>;
    case "cancelled":
      return <Badge variant="muted">Annulée</Badge>;
  }
}
