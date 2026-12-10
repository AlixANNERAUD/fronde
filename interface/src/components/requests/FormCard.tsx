// Questions answered together, then sent at once.

import { useRef, useState } from "react";
import { draftOf, responseOf, type Draft } from "../../model/answer";
import { check, type Invalid } from "../../protocol/check";
import type { CallBy, Outcome, Response } from "../../protocol/generated";
import { Badge, Card, CardContent, CardHeader } from "../primitives";
import { ChoiceField } from "./ChoiceField";
import {
  AnswerButtons,
  CARD_CLASS,
  ClosedFooter,
  ErrorLine,
  Note,
  outside,
  RequestPageLink,
  PRE,
  WideBadge,
  type CardProps,
} from "./common";
import { InputField } from "./InputField";

/** Who asks, as the card's header says it. */
function asker(from: string | undefined, server: boolean, questions: number): string {
  const what = questions > 1 ? "Questions" : "Question";
  return from === undefined ? `${what} de Fronde` : `${what} de « ${from} » ${outside(server)}`;
}

/** Whose calls an upstream server was serving when it asked. */
function callsText(during: CallBy[]): string | undefined {
  const names = during.map((call) => (call.by === "assistant" ? "Fronde" : `« ${call.name} » (client MCP)`));
  if (names.length === 0) return undefined;
  return names.length === 1
    ? `Pendant un appel de ${names[0]}`
    : `Pendant des appels de ${names.join(", ")}`;
}

/** The material to review, as it is: in monospace, read left to right, scrolling when long. */
function Body({ body }: { body: string | undefined }) {
  if (body === undefined) return null;
  return (
    <pre dir="ltr" className={PRE}>
      {body}
    </pre>
  );
}

export function FormCard(props: CardProps<"form">) {
  const { item, card } = props;
  // A form with no field and the approval button is a proposal, whoever the asker is.
  const title =
    card.fields.length === 0 && card.submit === "Approuver"
      ? "Proposition"
      : asker(item.from, item.server, card.fields.length);
  if (item.outcome === null) return <OpenFormCard {...props} title={title} />;
  return (
    <Card className={CARD_CLASS}>
      <CardHeader>{title}</CardHeader>
      <CardContent className="gap-1">
        {card.message && card.fields.length === 0 && (
          <p className="text-sm whitespace-pre-wrap wrap-break-word">{card.message}</p>
        )}
        <Body body={card.body} />
        {card.fields.map((field) => (
          <p key={field.key} className="text-sm wrap-break-word text-muted-foreground">
            {field.type === "choice" ? field.question : field.title}
          </p>
        ))}
      </CardContent>
      <ClosedFooter by={item.by}>
        <Ended outcome={item.outcome} />
      </ClosedFooter>
    </Card>
  );
}

function OpenFormCard({ item, card, open, send, title }: CardProps<"form"> & { title: string }) {
  // One draft per field; a card's fields never change.
  const [drafts, setDrafts] = useState(() => card.fields.map(draftOf));
  const [invalid, setInvalid] = useState<Invalid>();
  const [sent, setSent] = useState(false);
  const secrets = useRef(new Map<number, HTMLInputElement>());
  const { id, refusal } = item;
  // Sent: wait for the server to close the card, unless it refused the answer.
  const disabled = !open || (sent && refusal === undefined);

  // A secret typed is emptied once the answer went out: a refused answer is typed anew.
  const emptySecrets = () => {
    for (const box of secrets.current.values()) box.value = "";
  };
  // An answer that did not go out leaves the card as it was, to send again.
  const answer = (response: Response) => {
    if (!send({ type: "answer", id, response })) return;
    setSent(true);
    emptySecrets();
  };
  const submit = () => {
    const made = responseOf(card.fields, drafts, (index) => secrets.current.get(index)?.value ?? "");
    const error = "invalid" in made ? made.invalid : check(card, made.response);
    setInvalid(error ?? undefined);
    if (!error && "response" in made) answer(made.response);
  };
  const calls = callsText(card.during ?? []);
  const cardError = invalid && invalid.key === null ? invalid.message : refusal;
  return (
    <Card className={CARD_CLASS}>
      <CardHeader>{title}</CardHeader>
      <CardContent className="gap-6">
        {card.message && <p className="text-sm whitespace-pre-wrap wrap-break-word">{card.message}</p>}
        <Body body={card.body} />
        <RequestPageLink url={card.url} />
        {calls && <p className="text-xs text-muted-foreground">{calls}</p>}
        {card.truncated && <Note>Texte tronqué : le milieu est omis.</Note>}
        {card.replaced && <Note>Caractères cachés remplacés par �.</Note>}
        {card.fields.map((field, index) => {
          const common = {
            prefix: `r${id}-q${index}`,
            draft: drafts[index] ?? draftOf(field),
            change: (change: Partial<Draft>) =>
              setDrafts((drafts) =>
                drafts.map((draft, at) => (at === index ? { ...draft, ...change } : draft)),
              ),
            error: invalid?.key === field.key ? invalid.message : undefined,
            disabled,
            onSubmit: submit,
          };
          return field.type === "choice" ? (
            <ChoiceField key={field.key} field={field} {...common} />
          ) : (
            <InputField
              key={field.key}
              field={field}
              secretBox={(box) => {
                if (box) secrets.current.set(index, box);
              }}
              {...common}
            />
          );
        })}
        {cardError !== undefined && <ErrorLine>{cardError}</ErrorLine>}
        {/* Right above the send button: an outside asker gets the answer as it is. */}
        {item.from !== undefined && (
          <p role="note" className="text-xs font-medium wrap-break-word">
            Ce que tu saisis est envoyé à « {item.from} » {outside(item.server)}. N'y mets jamais de mot de
            passe ni de code.
          </p>
        )}
      </CardContent>
      <AnswerButtons
        submit={card.submit ?? "Envoyer"}
        disabled={disabled}
        onDecline={() => {
          setInvalid(undefined);
          emptySecrets();
          answer({ type: "decline" });
        }}
        onSubmit={submit}
      />
    </Card>
  );
}

export function Ended({ outcome }: { outcome: Outcome }) {
  switch (outcome.type) {
    case "answered":
      return outcome.summary === "" ? (
        <Badge>Répondu</Badge>
      ) : (
        <WideBadge>Réponse : {outcome.summary}</WideBadge>
      );
    case "saved":
      return <Badge>Enregistré</Badge>;
    case "declined":
      return <Badge variant="destructive">Refusée</Badge>;
    case "expired":
      return <Badge variant="muted">Expirée</Badge>;
    case "cancelled":
      return <Badge variant="muted">Annulée</Badge>;
  }
}
