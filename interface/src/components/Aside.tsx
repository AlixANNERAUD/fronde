// A question about a selection in an independent conversation. This holds neither the current
// conversation's draft nor that of /new: their files, quotes and text stay where they were.

import { useState } from "react";
import { chosen, type Choice } from "../model/choice";
import { quoteMessage } from "../model/quote";
import { HIDDEN, trim } from "../protocol/check";
import type { ProviderChoice } from "../protocol/generated";
import { ModelPicker } from "./ModelPicker";
import { Button, Textarea } from "./primitives";

type Props = {
  excerpt: string;
  providers: ProviderChoice[];
  open: boolean;
  creating: boolean;
  onCreate: (text: string, choice: Choice) => void;
  onCancel: () => void;
  onStop?: () => void;
};

export function Aside({ excerpt, providers, open, creating, onCreate, onCancel, onStop }: Props) {
  const [question, setQuestion] = useState("");
  const [choice, setChoice] = useState<Choice>(() => chosen(providers, {}));
  const shown = chosen(providers, choice);
  // Unlike a new blank draft, this carries data out of an existing conversation. If a picker
  // falls back to another destination, the owner must see and accept the change before sending.
  const changed = choice.provider !== shown.provider || choice.model !== shown.model;
  const message = trim(question);
  // Use visibility to validate, not to rewrite legitimate text (such as joined emoji).
  const visible = Array.from(message).some((character) => !HIDDEN.test(character) && trim(character) !== "");
  const ready = open && !creating && !changed && !!shown.provider && visible;
  const submit = () => {
    if (!ready) return;
    const quote = { key: 1, text: excerpt, prefix: "", suffix: "", comment: "" };
    onCreate(quoteMessage([quote], message), shown);
  };
  return (
    <section
      aria-label="Aparté"
      className="mx-auto flex max-h-[60dvh] max-w-3xl flex-col gap-2 overflow-y-auto"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.nativeEvent.isComposing && !creating) onCancel();
      }}
    >
      <p className="text-sm font-medium">Aparté · Seuls cet extrait et ta question seront envoyés.</p>
      <blockquote className="max-h-32 shrink-0 overflow-auto border-s-3 ps-2 text-sm wrap-break-word whitespace-pre-wrap text-muted-foreground">
        {excerpt}
      </blockquote>
      {providers.length > 0 ? (
        <ModelPicker providers={providers} choice={choice} disabled={creating} onChange={setChoice} />
      ) : (
        <p role="status">Aucun fournisseur disponible.</p>
      )}
      {changed && shown.provider && (
        <p role="alert" className="text-sm">
          Le choix précédent n’est plus disponible.{" "}
          <Button size="small" variant="outline" disabled={creating} onClick={() => setChoice(shown)}>
            Confirmer le choix affiché
          </Button>
        </p>
      )}
      <Textarea
        autoFocus
        aria-label="Question de l’aparté"
        placeholder="Ta question sur cet extrait…"
        className="max-h-32 shrink-0"
        maxLength={4000}
        disabled={creating}
        value={question}
        onChange={(event) => setQuestion(event.target.value)}
      />
      <div className="flex flex-wrap items-center justify-end gap-2">
        {onStop && (
          <Button size="small" variant="outline" aria-label="Arrêter la réponse en cours" disabled={!open} onClick={onStop}>
            Stop
          </Button>
        )}
        {(!open || creating) && (
          <p role="status" className="text-xs text-muted-foreground">
            {!open ? "Reconnexion…" : "Création de la conversation…"}
          </p>
        )}
        <Button size="small" variant="ghost" aria-label="Annuler l’aparté" disabled={creating} onClick={onCancel}>
          Annuler
        </Button>
        <Button size="small" className="max-w-full whitespace-normal" disabled={!ready} onClick={submit}>
          Envoyer dans une nouvelle conversation
        </Button>
      </div>
    </section>
  );
}
