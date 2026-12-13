// Generated from crates/protocol by `mise run interface-types`. Do not edit.

export type ThreadId = number;

export type Attachment = { 
/**
 * 32 hexadecimal digits, made by the server.
 */
id: string, 
/**
 * The name the owner's file had, cleaned. It is text to show, never a path.
 */
name: string, 
/**
 * Sniffed from the bytes, never taken from the browser. The four types of
 * [`INLINE_IMAGE_TYPES`] are images; any other is a file.
 */
media_type: string, 
/**
 * Bytes.
 */
size: number, };

export type FileKind = "folder" | "file" | "link" | "other";

export type FileEntry = { name: string, kind: FileKind, 
/**
 * In bytes; 0 for what is not a file.
 */
size: number, modified: string | null, };

export type FolderListing = { 
/**
 * The path of the thread's working folder on the node, to read an absolute path that a
 * message names.
 */
root: string, entries: Array<FileEntry>, 
/**
 * The folder holds more entries than the node lists.
 */
truncated: boolean, };

export type ChangeKind = "added" | "deleted" | "modified";

export type FileChange = { path: string, change: ChangeKind, patch: string, additions: number, deletions: number, };

export type TurnChanges = { seq: number, files: Array<FileChange>, partial: boolean, };

export type ChangeSummary = { seq: number, files: number, additions: number, deletions: number, partial: boolean, };

export type ChangeHistory = { project: boolean, turns: Array<ChangeSummary>, };

export type Entry = { seq: number, at: string, event: Event, };

export type Event = { "type": "user", text: string, by?: string, 
/**
 * The files the owner sent with the message. The log keeps these references, never
 * the bytes.
 */
attachments?: Array<Attachment>, }
  | { "type": "assistant", text: string, }
  | { "type": "thought", text: string, truncated?: boolean, }
  | { "type": "tool", id: string, title: string, state: ToolState, detail?: ToolDetail, }
  | { "type": "permission", id: number, title: string, }
  | { "type": "permission_answered", id: number, allowed: boolean, }
  | { "type": "turn_ended", outcome: TurnOutcome, }
  | { "type": "team_follow_up", thread: ThreadId, }
  | { "type": "team_result", text: string, reviewed: boolean, 
/**
 * The last retry's answer, for the chat when it differs from the original answer.
 */
replacement?: string, }
  | { "type": "notice", text: string, }
  | { "type": "report", id: string, title: string, }
  | { "type": "request", id: number, card: Card, from?: string, server?: boolean, 
/**
 * The sub-agent whose result started the turn that asks: the card says so, since that
 * turn follows text the owner did not write.
 */
woken_by?: WokenBy, 
/**
 * How many sub-agents' results, held for the owner's message, that message carried
 * to the agent in the turn that asks: the card says so, since the turn follows their
 * text too.
 */
carries?: number, }
  | { "type": "request_closed", id: number, outcome: Outcome, by?: string, }
  | { "type": "child_ended", thread: ThreadId, title: string, outcome: TurnOutcome, summary: string, truncated?: boolean, }
  | { "type": "proposal_review" }
  | { "type": "woken", child_ended: number, }
  | { "type": "wakes_held", count: number, 
/**
 * The message logged last never reached the agent (its agent did not start): the
 * results it carried are held again, first.
 */
returned?: boolean, 
/**
 * Why they are held; an entry from before reasons were kept reads as
 * [`HoldReason::Budget`].
 */
reason?: HoldReason, }
  | { "type": "late_answer", request: number, 
/**
 * The message, as the thread's stream shows it once given.
 */
text: string, 
/**
 * For the agent only: how long a `secret_ref` lasts.
 */
note?: string, }
  | { "type": "late_dropped", count: number, };

export type WokenBy = { thread: ThreadId, title: string, };

export type ToolState = "running" | "done" | "failed";

export type ToolDetail = { kind?: ToolKind, 
/**
 * The command line of an `execute` call, at most [`MAX_TOOL_COMMAND`] characters.
 */
command?: string, 
/**
 * The files the call reads or changes, at most [`MAX_TOOL_FILES`].
 */
files?: Array<ToolFile>, 
/**
 * What a finished `execute` call printed, at most [`MAX_TOOL_OUTPUT`] characters: its
 * first and last lines around a marker when it printed more.
 */
output?: string, 
/**
 * The exit status of a finished command, when the agent gives one.
 */
exit?: number, };

export type ToolFile = { path: string, line?: number, };

export type TurnOutcome = "done" | "cancelled" | "refused" | "limit" | "error" | "archived";

export type HoldReason = "budget" | "stopped"
  | { "reserve": { window: WindowKind, used?: number, } };

export type ThreadStatus = "idle" | "queued" | "running" | "done" | "failed" | "cancelled";

export type ThreadSummary = { id: ThreadId, title: string, 
/**
 * The thread that started it, for a sub-agent's thread.
 */
parent?: ThreadId, status: ThreadStatus, 
/**
 * Requests waiting for an answer in its stream: « attend ta réponse ».
 */
open_requests: number, 
/**
 * Its last activity: its newest entry, or its last change.
 */
updated_at: string, archived?: boolean, 
/**
 * It stays at the top of its section.
 */
pinned?: boolean, 
/**
 * It is snoozed until this time; once it passes, the thread is active again.
 */
snoozed_until?: string, 
/**
 * It is settled: done for now, until something needs the owner.
 */
settled?: boolean, 
/**
 * It was marked unread, and no page opened it since.
 */
unread?: boolean, 
/**
 * The provider whose agent runs it: [`ProviderChoice::id`].
 */
provider: string, 
/**
 * The model it was given, a [`ModelChoice::id`]; none when it names none, and then an
 * OpenCode account's `model` applies at each start, else the agent's default.
 */
model?: string, can_choose_model?: boolean, };

export type ProviderChoice = { id: string, 
/**
 * The product's name.
 */
name: string, 
/**
 * The models its agent offered when it last started; empty until it started once.
 */
models: Array<ModelChoice>, };

export type ModelChoice = { id: string, name: string, };

export type ClientMsg = { "type": "hello", last_seq: number, log_id?: string, thread?: ThreadId, }
  | { "type": "send", text: string, thread?: ThreadId, attachments?: Array<string>, }
  | { "type": "send_with_receipt", client_id: string, thread: ThreadId, log_id: string, last_seq: number, text: string, attachments?: Array<string>, }
  | { "type": "send_on_model", client_id: string, thread: ThreadId, provider: string, model: string, text: string, attachments?: Array<string>, }
  | { "type": "cancel", thread?: ThreadId, }
  | { "type": "answer", id: number, response: Response, }
  | { "type": "create", client_id: string, text: string, provider?: string, model?: string, 
/**
 * As in [`ClientMsg::Send`].
 */
attachments?: Array<string>, }
  | { "type": "rename", thread: ThreadId, title: string, }
  | { "type": "archive", thread: ThreadId, archived: boolean, }
  | { "type": "organize", thread: ThreadId, change: Organization, };

export type Organization = { "type": "pin" }
  | { "type": "unpin" }
  | { "type": "snooze", until: string, }
  | { "type": "unsnooze" }
  | { "type": "settle" }
  | { "type": "unsettle" }
  | { "type": "mark_unread" }
  | { "type": "mark_read" };

export type ServerMsg = { "type": "hello", log_id: string, last_seq: number, user?: string, thread?: ThreadId, no_sign_in?: boolean, simple?: boolean, 
/**
 * The most bytes one file may have: `[web] attachment_size`.
 */
attachment_size?: number, send_receipts?: boolean, }
  | { "type": "entry" } & Entry
  | { "type": "refused", id: number, reason: string, }
  | { "type": "threads", threads: Array<ThreadSummary>, providers?: Array<ProviderChoice>, }
  | { "type": "created", client_id: string, thread: ThreadId, }
  | { "type": "sent", client_id: string, thread: ThreadId, log_id: string, seq: number, }
  | { "type": "sent_on_model", client_id: string, thread: ThreadId, log_id: string, seq: number, }
  | { "type": "thread_refused", thread?: ThreadId, client_id?: string, reason: string, }
  | { "type": "usage", reserve: number, usage: Array<AccountUsage>, accounts?: Array<AccountActivity>, };

export type Card = { "kind": "permission", 
/**
 * What the tool would do, in one line.
 */
title: string, tool?: ToolKind, 
/**
 * What the tool would do, in detail: the command, the files, a summary of the changes,
 * a plan.
 */
body?: string, 
/**
 * The agent's own options, in its order.
 */
options: Array<PermissionChoice>, 
/**
 * Part of the title or the body was left out to fit: the card says so.
 */
truncated?: boolean, 
/**
 * Hidden characters were replaced by `�`: the card says so.
 */
replaced?: boolean, }
  | { "kind": "form", 
/**
 * Shown above the fields; empty when the fields say it all.
 */
message?: string, 
/**
 * Preformatted material to review before answering.
 */
body?: string, fields: Array<Field>, 
/**
 * The send button's label, "Envoyer" when absent.
 */
submit?: string, 
/**
 * Part of a text was left out to fit (an elicitation's): the card says so.
 */
truncated?: boolean, 
/**
 * Hidden characters were replaced by `�`: the card says so.
 */
replaced?: boolean, 
/**
 * For an upstream server's form, whose calls it was serving when it asked: Fronde's
 * own, never a name the server or a client could fake.
 */
during?: Array<CallBy>, 
/**
 * A page to open, over https, shown as a button naming its host: only on Fronde's own
 * forms (an account's sign-in by device code), never on an agent's or a server's.
 */
url?: string, }
  | { "kind": "secret", 
/**
 * What to type, in a few words.
 */
label: string, 
/**
 * Why it is needed.
 */
reason: string, placeholder?: string, 
/**
 * A sign-in or setup page, over https, shown as a button naming its host.
 */
url?: string, 
/**
 * The web origin the secret is for: a secret kept for this conversation can be typed on
 * it only. With [`Remember`], the same origin.
 */
origin?: string, 
/**
 * Offered, whenever the asker offers it, besides keeping it for this conversation:
 * keep the secret, sealed, under this name for this origin.
 */
remember?: Remember, };

export type CallBy = { "by": "assistant" }
  | { "by": "client", name: string, };

export type Field = { "type": "choice", key: string, 
/**
 * A short chip above the question.
 */
header?: string, question: string, options: Array<ChoiceOption>, 
/**
 * Several options may be picked.
 */
multi: boolean, 
/**
 * "Autre…" with free text is offered besides the options.
 */
other: boolean, required: boolean, 
/**
 * A precision may be added to the answer: false where the asker has nowhere to put
 * it, such as a plain choice of an elicitation.
 */
note?: boolean, 
/**
 * The label of the option picked when the card opens; none by default. Only the hub's
 * own cards set it, never a card that asks the user's opinion.
 */
default?: string, }
  | { "type": "text", key: string, title: string, description?: string, placeholder?: string, 
/**
 * What the text must be, checked by [`check`].
 */
format?: TextFormat, 
/**
 * In characters; [`MAX_TEXT`] at most whatever `max_length` says.
 */
min_length?: number, max_length?: number, 
/**
 * What the box holds at first.
 */
default?: string, required: boolean, }
  | { "type": "number", key: string, title: string, description?: string, integer: boolean, min?: number, max?: number, default?: number, required: boolean, }
  | { "type": "toggle", key: string, title: string, description?: string, 
/**
 * Whether it starts on.
 */
default: boolean, }
  | { "type": "secret", key: string, title: string, 
/**
 * Where the secret goes, in a sentence.
 */
description?: string, required: boolean, };

export type TextFormat = "email" | "uri" | "date" | "date_time";

export type ChoiceOption = { label: string, description?: string, 
/**
 * Text shown in monospace when the option is picked: a sample, a diff, a layout.
 */
preview?: string, recommended?: boolean, };

export type PermissionChoice = { 
/**
 * The agent's id for the option: what the answer names.
 */
id: string, kind: PermissionKind, 
/**
 * The button's words, when its kind's do not say enough: only on Fronde's own cards.
 */
label?: string, 
/**
 * The agent's own words for the option, when they say more than its kind, such as what
 * "always" covers.
 */
detail?: string, };

export type PermissionKind = "allow_once" | "allow_always" | "reject_once" | "reject_always";

export type ToolKind = "read" | "edit" | "delete" | "move" | "search" | "execute" | "think" | "fetch" | "switch_mode" | "other";

export type Remember = { name: string, origin: string, 
/**
 * A secret was already kept under `name` for `origin` when the card was asked: keeping this
 * one replaces it, and the card says so.
 */
replaces?: boolean, };

export type Keep = "conversation" | "day" | "month" | "stored";

export type KeyPlace = "keychain" | "file" | "systemd";

export type Response = { "type": "form", values: { [key in string]: FieldValue }, }
  | { "type": "permission", choice: string, }
  | { "type": "secret", value: SecretValue, keep: Keep, }
  | { "type": "decline" };

export type FieldValue = boolean | number | string | SecretAnswer | ChoiceAnswer;

export type SecretValue = string;

export type SecretAnswer = { secret: SecretValue, };

export type ChoiceAnswer = { 
/**
 * Labels of the picked options, in the card's order.
 */
selected: Array<string>, 
/**
 * The "Autre…" text.
 */
other?: string, 
/**
 * A precision added to the answer.
 */
note?: string, };

export type Outcome = { "type": "answered", summary: string, }
  | { "type": "saved", kept: Keep, new_key?: KeyPlace, }
  | { "type": "declined" }
  | { "type": "expired" }
  | { "type": "cancelled" };

export type AccountActivity = { account: string, provider: string, running: number, idle: number, queued: number, };

export type AccountUsage = { 
/**
 * The account's name (`[accounts.<name>]`, `claude` for the legacy form's): whose
 * subscription the windows are. Read from `provider` too, as readings were first stored.
 */
account: string, 
/**
 * When the latest reading that changed these windows was received: how old they are.
 */
known_since: string, 
/**
 * At most one per [`WindowKind`].
 */
windows: Array<Window>, };

export type Window = { kind: WindowKind, 
/**
 * The fraction used, from 0 to 1, when the provider gave one.
 */
used?: number, status?: LimitStatus, 
/**
 * When the provider says the window starts again.
 */
resets_at?: string, 
/**
 * When Fronde received the reading.
 */
as_of: string, 
/**
 * Set by [`Window::now`] once `resets_at` has passed: the window started again since it
 * was read.
 */
reset_since_reading?: boolean, };

export type WindowKind = 'session' | 'weekly' | `weekly_model:${string}` | 'extra' | `other:${string}`;

export type LimitStatus = "allowed" | "warning" | "rejected";

export const MAIN_THREAD = 1;
export const CLOSE_SIGNED_OUT = 4401;
export const MAX_TITLE = 80;
export const MAX_SNOOZE_DAYS = 365;
export const MAX_ATTACHMENTS = 10;
export const MAX_TURN_THOUGHT = 16000;
export const INLINE_IMAGE_TYPES = ["image/png","image/jpeg","image/gif","image/webp"];
export const MAX_VIEWED_SIZE = 10485760;
export const MAX_TEXT = 2000;
export const MAX_SECRET = 16384;
export const BROWSER_SETUP_PAGE = "/auth/browser/setup";
export const BROWSER_SETUP_PAGE_WITHOUT_PACKAGE = "/auth/browser/setup?package=none";

export const PERMISSION_LABELS: Record<PermissionKind, string> = {
  allow_once: "Autoriser une fois",
  allow_always: "Toujours autoriser",
  reject_once: "Refuser",
  reject_always: "Toujours refuser",
};

export const TOOL_LABELS: Record<ToolKind, string> = {
  read: "Lecture",
  edit: "Modification",
  delete: "Suppression",
  move: "Déplacement",
  search: "Recherche",
  execute: "Commande",
  think: "Réflexion",
  fetch: "Accès web",
  switch_mode: "Changement de mode",
  other: "Outil",
};
