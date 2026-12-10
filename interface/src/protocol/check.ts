// A port of `fronde_protocol::request::check` and `check_title`, so that the page can say what
// is wrong before it sends. The server stays the judge. `vectors.json`, written by the Rust
// tests, holds the answers both must agree on.

import {
  MAX_SECRET,
  MAX_TEXT,
  MAX_TITLE,
  type Card,
  type ChoiceAnswer,
  type Field,
  type FieldValue,
  type Keep,
  type Remember,
  type Response,
  type SecretAnswer,
  type TextFormat,
} from "./generated";

/** Why an answer does not fit its card: the field it is about, if any, and what to fix. */
export type Invalid = { key: string | null; message: string };

type ChoiceFieldType = Extract<Field, { type: "choice" }>;
type TextFieldType = Extract<Field, { type: "text" }>;
type NumberFieldType = Extract<Field, { type: "number" }>;

/** The characters a card never shows as they are, as `fronde_protocol::text::hidden`. */
export const HIDDEN = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Co}\p{Cn}\p{Cs}\p{Default_Ignorable_Code_Point}]/u;

/** `text` without the blank around it, as Rust's `trim`: `String.trim` also drops U+FEFF. */
export function trim(text: string): string {
  return text.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, "");
}

/** The characters of `text`, counted as Rust counts them. */
export function characters(text: string): number {
  return [...text].length;
}

/** The title to give a thread, or why `title` is not one. */
export function checkTitle(title: string): { title: string } | { error: string } {
  const kept = trim(title);
  if (kept === "") return { error: "Le titre est vide." };
  if (characters(kept) > MAX_TITLE) {
    return { error: `Le titre est trop long (${MAX_TITLE} caractères au plus).` };
  }
  if (HIDDEN.test(kept)) return { error: "Le titre contient un caractère invisible ou de contrôle." };
  return { title: kept };
}

/** A number as a person writes it: no `.0`, no exponent. */
export function showNumber(number: number): string {
  if (Object.is(number, -0)) return "-0";
  const text = String(number);
  const exponent = /^(-?)(\d)(?:\.(\d+))?e([+-]\d+)$/.exec(text);
  if (!exponent) return text;
  const [, sign = "", head = "", tail = "", power = ""] = exponent;
  const digits = head + tail;
  const point = 1 + Number(power);
  return point <= 0
    ? `${sign}0.${"0".repeat(-point)}${digits}`
    : `${sign}${digits}${"0".repeat(point - digits.length)}`;
}

function invalid(key: string | null, message: string): Invalid {
  return { key, message };
}

/** Why `response` does not answer `card`; `null` when it does. A decline answers any card. */
export function check(card: Card, response: Response): Invalid | null {
  if (response.type === "decline") return null;
  if (card.kind === "permission" && response.type === "permission") {
    return card.options.some((option) => option.id === response.choice)
      ? null
      : invalid(null, "Ce choix n'est pas proposé.");
  }
  if (card.kind === "form" && response.type === "form") {
    return checkForm(card.fields, response.values);
  }
  if (card.kind === "secret" && response.type === "secret") {
    return checkSecret(card.remember, response.value, response.keep);
  }
  return invalid(null, "Cette réponse ne correspond pas à la demande.");
}

const bytes = (text: string) => new TextEncoder().encode(text).length;
const tooLongSecret = (key: string | null) =>
  invalid(key, `Secret trop long : ${MAX_SECRET} octets au plus.`);

function checkSecret(remember: Remember | undefined, value: string, keep: Keep): Invalid | null {
  if (value === "") return invalid(null, "Saisis le secret, ou refuse la demande.");
  if (bytes(value) > MAX_SECRET) return tooLongSecret(null);
  if ((keep === "month" || keep === "stored") && !remember) {
    return invalid(null, "Cette demande ne propose pas de garder le secret.");
  }
  return null;
}

/** What a value is, as the server reads its JSON. */
function kindOf(value: FieldValue): "toggle" | "number" | "text" | "secret" | "choice" {
  if (typeof value === "boolean") return "toggle";
  if (typeof value === "number") return "number";
  if (typeof value === "string") return "text";
  return "secret" in value && Object.keys(value).length === 1 ? "secret" : "choice";
}

const mismatch = (key: string) => invalid(key, "Cette réponse ne correspond pas à la question.");

function checkForm(fields: Field[], values: { [key: string]: FieldValue | undefined }): Invalid | null {
  const unknown = Object.keys(values)
    .sort()
    .find((key) => !fields.some((field) => field.key === key));
  if (unknown !== undefined) return invalid(unknown, "La réponse nomme une question inconnue.");
  for (const field of fields) {
    const value = Object.hasOwn(values, field.key) ? values[field.key] : undefined;
    const error = checkValue(field, value);
    if (error) return error;
  }
  return null;
}

function checkValue(field: Field, value: FieldValue | undefined): Invalid | null {
  const { key } = field;
  const kind = value === undefined ? undefined : kindOf(value);
  switch (field.type) {
    case "choice":
      if (value !== undefined && kind !== "choice") return mismatch(key);
      return checkChoice(field, value as ChoiceAnswer | undefined);
    case "text":
      if (value !== undefined && kind !== "text") return mismatch(key);
      return checkText(field, (value as string | undefined) ?? "");
    case "number":
      if (value === undefined) return field.required ? invalid(key, "Remplis ce champ.") : null;
      if (kind !== "number") return mismatch(key);
      return checkNumber(field, value as number);
    case "toggle":
      return value === undefined || kind === "toggle" ? null : mismatch(key);
    case "secret": {
      if (value === undefined) return field.required ? invalid(key, "Saisis ce secret.") : null;
      if (kind !== "secret") return mismatch(key);
      const { secret } = value as SecretAnswer;
      if (secret === "" && field.required) return invalid(key, "Saisis ce secret.");
      return bytes(secret) > MAX_SECRET ? tooLongSecret(key) : null;
    }
  }
}

function checkChoice(field: ChoiceFieldType, answer: ChoiceAnswer | undefined): Invalid | null {
  const { key } = field;
  // Before anything else: an optional question left unanswered may still carry a note.
  for (const text of [answer?.other, answer?.note]) {
    if (text !== undefined && characters(text) > MAX_TEXT) {
      return invalid(key, `Texte trop long : ${MAX_TEXT} caractères au plus.`);
    }
  }
  // `note` is left out of a card when it is allowed.
  if (field.note === false && answer?.note !== undefined) {
    return invalid(key, "Cette question n'accepte pas de précision.");
  }
  const selected = answer?.selected ?? [];
  const picked = selected.length + (answer?.other !== undefined ? 1 : 0);
  if (picked === 0) return field.required ? invalid(key, "Réponds à cette question.") : null;
  const seen = new Set<string>();
  for (const label of selected) {
    if (!field.options.some((option) => option.label === label)) {
      return invalid(key, `« ${label} » n'est pas une des réponses proposées.`);
    }
    if (seen.has(label)) return invalid(key, `« ${label} » est choisie deux fois.`);
    seen.add(label);
  }
  if (answer?.other !== undefined) {
    if (!field.other) return invalid(key, "Cette question n'accepte pas d'autre réponse.");
    if (trim(answer.other) === "") return invalid(key, "Écris ta réponse, ou choisis une option.");
  }
  return !field.multi && picked > 1 ? invalid(key, "Une seule réponse possible.") : null;
}

/** A text field's answer, without the blank around it: blank counts as unanswered. */
function checkText(field: TextFieldType, value: string): Invalid | null {
  const { key } = field;
  const text = trim(value);
  if (text === "") return field.required ? invalid(key, "Remplis ce champ.") : null;
  const length = characters(text);
  const max = Math.min(field.max_length ?? MAX_TEXT, MAX_TEXT);
  if (length > max) return invalid(key, `Texte trop long : ${max} caractères au plus.`);
  if (field.min_length !== undefined && length < field.min_length) {
    return invalid(key, `Texte trop court : ${field.min_length} caractères au moins.`);
  }
  if (field.format === undefined) return null;
  const [valid, message] = FORMATS[field.format];
  return valid(text) ? null : invalid(key, message);
}

const FORMATS: Record<TextFormat, [(text: string) => boolean, string]> = {
  email: [isEmail, "Adresse e-mail invalide."],
  uri: [isUri, "Adresse invalide : elle commence par https:// par exemple."],
  date: [isDate, "Date invalide : AAAA-MM-JJ."],
  date_time: [isDateTime, "Date et heure invalides."],
};

const SPACE = /\p{White_Space}/u;

function isEmail(text: string): boolean {
  return !SPACE.test(text) && /^[^@]+@[^@.]+\.[^@]+$/u.test(text);
}

function isUri(text: string): boolean {
  return !SPACE.test(text) && /^[A-Za-z][A-Za-z0-9+.-]*:.+$/u.test(text);
}

function isCalendarDay(year: number, month: number, day: number): boolean {
  const date = new Date(Date.UTC(2000, month - 1, day));
  date.setUTCFullYear(year, month - 1, day);
  return date.getUTCMonth() === month - 1 && date.getUTCDate() === day;
}

function isDate(text: string): boolean {
  const match = /^(\d{4})-(\d{1,2})-(\d{1,2})$/.exec(text);
  return match !== null && isCalendarDay(Number(match[1]), Number(match[2]), Number(match[3]));
}

/** An RFC 3339 date and time, such as `2026-11-17T14:30:00+01:00`. */
export function isDateTime(text: string): boolean {
  const match =
    /^(\d{4})-(\d\d)-(\d\d)[Tt ](\d\d):(\d\d):(\d\d)(?:\.\d+)?(?:[Zz]|[+-](\d\d):(\d\d))$/.exec(text);
  if (!match) return false;
  const [year, month, day, hour, minute, second, zoneHour, zoneMinute] = match
    .slice(1)
    .map((part) => Number(part ?? 0)) as [number, number, number, number, number, number, number, number];
  return (
    isCalendarDay(year, month, day) &&
    hour < 24 &&
    minute < 60 &&
    second <= 60 &&
    zoneHour < 24 &&
    zoneMinute < 60
  );
}

function checkNumber(field: NumberFieldType, number: number): Invalid | null {
  const { key, integer, min, max } = field;
  if (!Number.isFinite(number)) return invalid(key, "Nombre invalide.");
  // Integers beyond 2^53 lose their last digits as JSON numbers.
  if (integer && !Number.isSafeInteger(number)) return invalid(key, "Un nombre entier est attendu.");
  if (min !== undefined && number < min) {
    return invalid(key, `Le nombre doit être au moins ${showNumber(min)}.`);
  }
  if (max !== undefined && number > max) {
    return invalid(key, `Le nombre doit être au plus ${showNumber(max)}.`);
  }
  return null;
}
