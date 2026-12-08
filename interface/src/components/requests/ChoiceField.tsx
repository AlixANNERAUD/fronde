// One question: its options as radios (one answer) or boxes (several), « Autre… » with its text,
// a note, and the picked option's preview: under it on a phone, beside the options from `md:`.

import { useState, type ReactNode } from "react";
import { OTHER } from "../../model/answer";
import type { Field } from "../../protocol/generated";
import { Badge, Button, cn, Input, Textarea } from "../primitives";
import { ErrorLine } from "./common";
import { submitOnEnter, type FieldProps } from "./fields";

type ChoiceFieldType = Extract<Field, { type: "choice" }>;

export function ChoiceField(props: FieldProps & { field: ChoiceFieldType }) {
  const { field, prefix, draft, change, error, disabled } = props;
  const [noting, setNoting] = useState(false);
  const { options, multi } = field;
  const picked = (label: string) => (multi ? draft.ticked.includes(label) : draft.radio === label);
  // The preview of the option picked last that has one.
  const last = multi ? draft.ticked.at(-1) : draft.radio;
  const preview = options.find((option) => option.label === last)?.preview;
  const previews = options.some((option) => option.preview !== undefined);
  const otherOpen = multi ? draft.otherTicked : draft.radio === OTHER;
  const keys = submitOnEnter(props);

  const control = (value: string, checked: boolean, onChange: (on: boolean) => void, name: string) => (
    <input
      type={multi ? "checkbox" : "radio"}
      name={prefix}
      value={value}
      aria-label={name}
      checked={checked}
      disabled={disabled}
      onChange={(event) => onChange(event.target.checked)}
      className="size-4 shrink-0 accent-primary"
    />
  );
  const toggle = (label: string, on: boolean) => {
    if (!multi) return change({ radio: label });
    const others = draft.ticked.filter((ticked) => ticked !== label);
    change({ ticked: on ? [...others, label] : others });
  };

  return (
    <fieldset className="flex min-w-0 flex-col gap-3">
      <legend className="mb-3 flex flex-col items-start gap-2 text-sm font-medium">
        {field.header !== undefined && <Badge variant="secondary">{field.header}</Badge>}
        <span className="wrap-break-word">{field.question}</span>
      </legend>
      <div className={previews ? "grid gap-3 md:grid-cols-2" : "flex flex-col gap-3"}>
        <div className="flex min-w-0 flex-col gap-2" onKeyDown={keys}>
          {options.map((option) => (
            <div key={option.label} className="flex flex-col gap-2">
              <Option
                control={control(
                  option.label,
                  picked(option.label),
                  (on) => toggle(option.label, on),
                  option.label,
                )}
              >
                <span className="flex flex-wrap items-center gap-2 font-medium wrap-break-word">
                  {option.label}
                  {option.recommended && <Badge variant="outline">Recommandé</Badge>}
                </span>
                {option.description !== undefined && (
                  <span className="wrap-break-word text-muted-foreground">{option.description}</span>
                )}
              </Option>
              {option.preview !== undefined && picked(option.label) && (
                <pre className="overflow-x-auto rounded-md bg-muted p-3 font-mono text-xs md:hidden">
                  {option.preview}
                </pre>
              )}
            </div>
          ))}
          {field.other && (
            <Option
              control={control(
                OTHER,
                otherOpen,
                (on) => change(multi ? { otherTicked: on } : { radio: OTHER }),
                "Autre",
              )}
            >
              <span className="font-medium">Autre…</span>
            </Option>
          )}
          {field.other && otherOpen && (
            <Input
              value={draft.other}
              placeholder="Ta réponse"
              aria-label="Autre réponse"
              autoComplete="off"
              disabled={disabled}
              onChange={(event) => change({ other: event.target.value })}
            />
          )}
        </div>
        {previews && (
          <pre className="hidden overflow-x-auto rounded-md bg-muted p-3 font-mono text-xs md:block">
            {preview ?? "Choisis une option pour voir l'aperçu."}
          </pre>
        )}
      </div>
      {error !== undefined && <ErrorLine>{error}</ErrorLine>}
      {/* `note` is left out of a card when it is allowed. */}
      {field.note !== false && (
        <>
          <Button
            variant="ghost"
            size="small"
            className="self-start px-2 text-muted-foreground"
            onClick={() => {
              // A note taken away is not sent.
              if (noting) change({ note: "" });
              setNoting(!noting);
            }}
          >
            {noting ? "Retirer la précision" : "Ajouter une précision"}
          </Button>
          {noting && (
            <Textarea
              aria-label="Précision"
              value={draft.note}
              placeholder="Une précision pour Fronde"
              rows={2}
              disabled={disabled}
              onChange={(event) => change({ note: event.target.value })}
            />
          )}
        </>
      )}
    </fieldset>
  );
}

/** A row as tall as a thumb that picks its control. */
function Option({ control, children }: { control: ReactNode; children: ReactNode }) {
  return (
    <label
      className={cn(
        "flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-md border p-3 text-sm",
        "has-checked:border-primary/30 has-checked:bg-primary/5",
      )}
    >
      {control}
      <span className="flex min-w-0 flex-col gap-1">{children}</span>
    </label>
  );
}
