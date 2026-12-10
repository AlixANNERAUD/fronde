// A form card's drafts, and the answer they make.

import { isDateTime, showNumber, trim, type Invalid } from "../protocol/check";
import type { Field, FieldValue, Response } from "../protocol/generated";

/**
 * The value of the « Autre… » radio: it starts with a control character, which the server
 * refuses in labels.
 */
export const OTHER = "\u001fautre";

/** What the user did with one field so far. */
export type Draft = {
  /** The radio picked, for a question with one answer; empty before a pick. */
  radio: string;
  /** The options ticked, for a question with several answers, in the order they were ticked. */
  ticked: string[];
  otherTicked: boolean;
  other: string;
  note: string;
  /** What a text or number field's box holds. */
  text: string;
  /** Whether a toggle is on. */
  on: boolean;
};

/** A field's draft before the user does anything: its default. */
export function draftOf(field: Field): Draft {
  const draft: Draft = {
    radio: "",
    ticked: [],
    otherTicked: false,
    other: "",
    note: "",
    text: "",
    on: false,
  };
  if (field.type === "text" && field.default !== undefined) {
    draft.text = field.format === "date_time" ? localDateTime(field.default) : field.default;
  } else if (field.type === "number" && field.default !== undefined) {
    draft.text = showNumber(field.default);
  } else if (field.type === "toggle") {
    draft.on = field.default;
  } else if (field.type === "choice" && field.default !== undefined) {
    if (field.multi) draft.ticked = [field.default];
    else draft.radio = field.default;
  }
  return draft;
}

const two = (number: number) => String(number).padStart(2, "0");

/**
 * An RFC 3339 date and time as a `datetime-local` box shows it, in the page's own time; blank
 * when it does not read as one.
 */
export function localDateTime(text: string): string {
  if (!isDateTime(text)) return "";
  const at = new Date(text);
  const day = `${at.getFullYear()}-${two(at.getMonth() + 1)}-${two(at.getDate())}`;
  return `${day}T${two(at.getHours())}:${two(at.getMinutes())}`;
}

/** A `datetime-local` box's value as RFC 3339, with the page's offset for that moment. */
export function withOffset(local: string): string {
  const seconds = local.length === 16 ? ":00" : "";
  const west = new Date(local).getTimezoneOffset();
  const minutes = Number.isNaN(west) ? 0 : -west;
  const sign = minutes < 0 ? "-" : "+";
  const absolute = Math.abs(minutes);
  return `${local}${seconds}${sign}${two(Math.floor(absolute / 60))}:${two(absolute % 60)}`;
}

/** A number typed in a box, or why it cannot be read. */
function readNumber(text: string): number | string {
  // A French keyboard types a decimal comma; "1,000" or "1.000" may be a thousand or one, so
  // the page asks rather than guess.
  const separators = text.match(/[.,]/g)?.length ?? 0;
  if (separators > 1 || (separators === 1 && /[.,]\d{3}$/.test(text))) {
    return "Nombre ambigu : écris-le sans séparateur de milliers, comme 1000 ou 3,5.";
  }
  const readable = /^[+-]?(\d+([.,]\d*)?|[.,]\d+)([eE][+-]?\d+)?$/.test(text);
  const number = readable ? Number(text.replace(",", ".")) : Number.NaN;
  return Number.isFinite(number) ? number : "Saisis un nombre, comme 12 ou 3,5.";
}

/**
 * The answer the drafts make: fields left blank are left out, for `check` to name. A number box
 * that holds no number is refused here, since no answer can say it. `secret` reads a secret
 * field's box, only now.
 */
export function responseOf(
  fields: Field[],
  drafts: Draft[],
  secret: (index: number) => string,
): { response: Response } | { invalid: Invalid } {
  const values: { [key: string]: FieldValue } = {};
  for (const [index, field] of fields.entries()) {
    const draft = drafts[index] ?? draftOf(field);
    switch (field.type) {
      case "choice": {
        let selected: string[] = [];
        let other: string | undefined;
        if (field.multi) {
          selected = field.options
            .map((option) => option.label)
            .filter((label) => draft.ticked.includes(label));
          if (draft.otherTicked) other = draft.other;
        } else if (draft.radio === OTHER) {
          other = draft.other;
        } else if (draft.radio !== "") {
          selected = [draft.radio];
        }
        const note = trim(draft.note) || undefined;
        if (selected.length === 0 && other === undefined && note === undefined) break;
        values[field.key] = { selected, other, note };
        break;
      }
      case "text": {
        const text = trim(draft.text);
        if (text === "") break;
        values[field.key] = field.format === "date_time" ? withOffset(text) : text;
        break;
      }
      case "number": {
        const text = trim(draft.text);
        if (text === "") break;
        const number = readNumber(text);
        if (typeof number === "string") {
          return { invalid: { key: field.key, message: number } };
        }
        values[field.key] = number;
        break;
      }
      case "toggle":
        values[field.key] = draft.on;
        break;
      case "secret": {
        const value = secret(index);
        if (value !== "") values[field.key] = { secret: value };
        break;
      }
    }
  }
  return { response: { type: "form", values } };
}
