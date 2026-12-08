// A text, number, toggle or secret field: its title, its description, then a box sized for a
// thumb (the keyboard a phone shows follows what the box takes), or a box to tick on a row as
// tall.

import type { Ref } from "react";
import type { Field, TextFormat } from "../../protocol/generated";
import { Input } from "../primitives";
import { ErrorLine } from "./common";
import { submitOnEnter, type FieldProps } from "./fields";
import { SecretBox } from "./SecretBox";

type InputFieldType = Exclude<Field, { type: "choice" }>;

const INPUT_TYPES: Record<TextFormat, string> = {
  email: "email",
  uri: "url",
  date: "date",
  date_time: "datetime-local",
};

type Props = FieldProps & { field: InputFieldType; secretBox: Ref<HTMLInputElement> };

export function InputField(props: Props) {
  const { field, prefix, draft, change, error, disabled } = props;
  const failed = error !== undefined && <ErrorLine>{error}</ErrorLine>;
  const keys = submitOnEnter(props);
  const about = field.description !== undefined && (
    <span className="text-sm wrap-break-word text-muted-foreground">{field.description}</span>
  );

  if (field.type === "toggle") {
    return (
      <div className="flex flex-col gap-2" onKeyDown={keys}>
        <label className="flex min-h-11 w-full cursor-pointer items-center gap-3 rounded-md border p-3">
          <input
            type="checkbox"
            aria-label={field.title}
            checked={draft.on}
            disabled={disabled}
            onChange={(event) => change({ on: event.target.checked })}
            className="size-4 shrink-0 accent-primary"
          />
          <span className="flex min-w-0 flex-col gap-1">
            <span className="text-sm font-medium wrap-break-word">{field.title}</span>
            {about}
          </span>
        </label>
        {failed}
      </div>
    );
  }

  const id = `${prefix}-input`;
  return (
    <div className="flex flex-col gap-2" onKeyDown={keys}>
      <label htmlFor={id} className="text-sm font-medium wrap-break-word">
        {field.title}
        {!field.required && <span className="font-normal text-muted-foreground"> (facultatif)</span>}
      </label>
      {about}
      {field.type === "secret" ? (
        <SecretBox id={id} ref={props.secretBox} disabled={disabled} />
      ) : (
        <Input
          id={id}
          // A number box as text: a browser's own number box loses "3,5" on a French keyboard.
          type={field.type === "text" && field.format ? INPUT_TYPES[field.format] : "text"}
          inputMode={field.type === "number" ? (field.integer ? "numeric" : "decimal") : undefined}
          placeholder={field.type === "text" ? field.placeholder : undefined}
          value={draft.text}
          autoComplete="off"
          disabled={disabled}
          onChange={(event) => change({ text: event.target.value })}
        />
      )}
      {failed}
    </div>
  );
}
