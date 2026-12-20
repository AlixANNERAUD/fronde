// One secret, typed in a masked box and never shown again.

import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { check } from "../../protocol/check";
import type { Keep, KeyPlace, Outcome, Remember, Response } from "../../protocol/generated";
import { KeyRound } from "../icons";
import { Badge, Card, CardContent, CardHeader } from "../primitives";
import {
  AnswerButtons,
  CARD_CLASS,
  ClosedFooter,
  ErrorLine,
  outside,
  RequestPageLink,
  WideBadge,
  type CardProps,
} from "./common";
import { SecretBox } from "./SecretBox";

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
        <Ended outcome={item.outcome} remember={card.remember} origin={card.origin} />
      </ClosedFooter>
    </Card>
  );
}

function OpenSecretCard({ item, card, open, send, header }: CardProps<"secret"> & { header: ReactNode }) {
  const box = useRef<HTMLInputElement>(null);
  const [keep, setKeep] = useState<Keep>("conversation");
  const [invalid, setInvalid] = useState<string>();
  const [sent, setSent] = useState(false);
  const { id, refusal } = item;
  const { remember, origin } = card;
  const disabled = !open || (sent && refusal === undefined);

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
    const response: Response = { type: "secret", value: box.current?.value ?? "", keep };
    const error = check(card, response);
    if (error) setInvalid(error.message);
    else answer(response);
  };
  const keys = (event: KeyboardEvent) => {
    if (event.target !== box.current || event.key !== "Enter" || event.nativeEvent.isComposing || disabled) return;
    event.preventDefault();
    submit();
  };
  const error = invalid ?? refusal;
  return (
    <Card className={CARD_CLASS}>
      {header}
      <CardContent className="gap-4">
        <p className="text-sm whitespace-pre-wrap wrap-break-word">{card.reason}</p>
        <RequestPageLink url={card.url} />
        <div className="flex flex-col gap-2" onKeyDown={keys}>
          <label htmlFor={`r${id}-secret`} className="text-sm font-medium wrap-break-word">
            {card.label}
          </label>
          <SecretBox id={`r${id}-secret`} ref={box} placeholder={card.placeholder} disabled={disabled} />
          <p className="text-sm wrap-break-word text-muted-foreground">{fate(keep, remember, origin)}</p>
        </div>
        <fieldset className="flex min-w-0 flex-col gap-2" disabled={disabled}>
          <legend className="mb-2 text-sm font-medium">Durée de conservation</legend>
          {lifetimes(remember, origin).map((choice) => (
            <label
              key={choice.keep}
              className="flex min-h-11 w-full items-center gap-3 rounded-md border p-3 has-checked:bg-primary/5"
            >
              <input
                type="radio"
                name={`r${id}-keep`}
                className="size-4 shrink-0 accent-primary"
                checked={keep === choice.keep}
                aria-describedby={choice.sealed && remember?.replaces ? `r${id}-replaces` : undefined}
                onChange={() => setKeep(choice.keep)}
              />
              <span className="min-w-0 text-sm font-medium wrap-break-word">{choice.label}</span>
            </label>
          ))}
          {remember?.replaces && (
            <p id={`r${id}-replaces`} className="text-sm wrap-break-word text-muted-foreground">
              Remplace le secret « {remember.name} » déjà gardé pour {remember.origin}
            </p>
          )}
        </fieldset>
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

/** The lifetimes the card offers: the sealed ones only where the asker offered to remember. */
function lifetimes(
  remember: Remember | undefined,
  origin: string | undefined,
): { keep: Keep; label: string; sealed: boolean }[] {
  const site = origin ? ` pour ${origin}` : "";
  const held = [
    { keep: "conversation" as const, label: `Cette conversation, 1 h${site}`, sealed: false },
    { keep: "day" as const, label: `Aujourd'hui, 24 h${site}`, sealed: false },
  ];
  if (!remember) return held;
  return [
    ...held,
    { keep: "month" as const, label: `30 jours pour ${remember.origin}`, sealed: true },
    { keep: "stored" as const, label: `Toujours pour ${remember.origin}`, sealed: true },
  ];
}

/** What happens to the secret with the lifetime picked. */
function fate(keep: Keep, remember: Remember | undefined, origin: string | undefined): string {
  const site = origin ? `, saisi seulement sur ${origin}` : "";
  if (keep === "day") {
    return `Pour cette conversation seulement, pendant 24 h${site}, jamais montré à l'agent.`;
  }
  if (!remember || keep === "conversation") {
    return `Pour cette conversation seulement, utilisable une fois${site}, jamais montré à l'agent.`;
  }
  const sealed = `Scellé sous le nom « ${remember.name} », envoyé seulement à ${remember.origin}`;
  return keep === "month" ? `${sealed}, effacé après 30 jours.` : `${sealed}.`;
}

/** Where a new master key was made, in a word. */
const KEY_PLACES: Record<KeyPlace, string> = {
  keychain: "trousseau",
  file: "fichier",
  systemd: "identifiant systemd",
};

/** How a secret card ended. Never the secret. */
function Ended({
  outcome,
  remember,
  origin,
}: {
  outcome: Outcome;
  remember: Remember | undefined;
  origin: string | undefined;
}) {
  const site = origin ? ` pour ${origin}` : "";
  switch (outcome.type) {
    case "saved":
      if (outcome.kept === "conversation") {
        return <WideBadge>Enregistré{site}, jamais montré à l'agent</WideBadge>;
      }
      if (outcome.kept === "day") {
        return (
          <WideBadge>
            Enregistré{site} pour 24 h, jamais montré à l'agent
          </WideBadge>
        );
      }
      return (
        <>
          <WideBadge>
            {outcome.kept === "month" ? "Gardé 30 jours" : "Gardé"}
            {remember && ` pour ${remember.origin}`}
          </WideBadge>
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
