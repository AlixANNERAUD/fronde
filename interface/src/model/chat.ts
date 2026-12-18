// What the chat shows, built from the conversation log's entries.

import type {
  Attachment,
  Card,
  Entry,
  HoldReason,
  Outcome,
  ServerMsg,
  ThreadId,
  ToolDetail,
  TurnOutcome,
  WokenBy,
} from "../protocol/generated";
import { Turns } from "./turns";
import { windowLabel } from "./usage";
export type { Turn } from "./turns";

/** `interrupted`: the turn ended before the tool did. */
export type ToolStatus = "running" | "done" | "failed" | "interrupted";

/** A permission from before permissions were requests: `open` only while its turn runs. */
export type PermissionStatus = "open" | "allowed" | "refused" | "expired";

export type RequestItem = {
  kind: "request";
  id: number;
  card: Card;
  /** Who asks, when it is not Fronde's assistant. */
  from: string | undefined;
  /** `from` is one of Fronde's upstream MCP servers, not a client. */
  server: boolean;
  wokenBy: WokenBy | undefined;
  carries: number;
  /** `null` while the request is open: a turn ending does not close it. */
  outcome: Outcome | null;
  /** Why the server refused this page's last answer, while the request is open. */
  refusal: string | undefined;
  /** Who answered, once closed, when it was not this page's user. */
  by: string | undefined;
};

/** One line or bubble of the chat. */
export type Item =
  | { kind: "user"; text: string; by: string | undefined; attachments?: Attachment[] }
  | { kind: "assistant"; text: string }
  /** `detail`: what the call does and gave, when the agent said. */
  | { kind: "tool"; id: string; title: string; status: ToolStatus; detail?: ToolDetail }
  /** The model's thinking, from providers that send it. */
  | { kind: "thought"; text: string; truncated: boolean }
  | { kind: "permission"; id: number; title: string; status: PermissionStatus }
  /** `plain`: what the simple mode says instead. */
  | { kind: "notice"; text: string; plain?: string }
  | { kind: "team_result"; status: string; replacement: string | undefined }
  | RequestItem
  | { kind: "child_ended"; thread: ThreadId; title: string; outcome: TurnOutcome };

/**
 * An item with the seq of its first entry. A changed row is a new object with the same `key`, so
 * that the page draws it again in place.
 */
export type Row = {
  /** The log's generation and the seq: seqs start again after a reset. */
  key: string;
  seq: number;
  item: Item;
  /** The turn the row's first entry belongs to, as [`Chat.turns`] indexes it. */
  turn: number;
};

export class Chat {
  rows: Row[] = [];
  lastSeq = 0;
  /** The log the entries come from, as the server's last hello named it. */
  logId: string | undefined;
  /** A shortened log can reuse both the server ID and old entry numbers. */
  generation = 0;
  private timeline = new Turns();
  private viewer: string | undefined;

  /** `thread`: the thread whose log this is, as the hello names it. */
  constructor(readonly thread?: ThreadId) {}

  get running(): boolean {
    return this.timeline.running;
  }

  /** Does the latest hello name both the viewer and the log? */
  get identified(): boolean {
    return typeof this.viewer === "string" && this.viewer.trim() !== "" &&
      typeof this.logId === "string" && this.logId.trim() !== "";
  }

  get turns() {
    return this.timeline.history;
  }

  /** Takes in what the server sent. */
  apply(message: ServerMsg): void {
    switch (message.type) {
      case "hello":
        // Another log, or one shorter than what the page shows (deleted and started again):
        // what the page shows is gone, the server replays the whole new log.
        if (
          (this.logId !== undefined && this.logId !== message.log_id) ||
          message.last_seq < this.lastSeq
        ) {
          this.rows = [];
          this.lastSeq = 0;
          this.timeline = new Turns();
          this.generation += 1;
        }
        this.logId = message.log_id;
        this.viewer = message.user;
        break;
      case "entry":
        this.applyEntry(message);
        break;
      case "refused":
        this.changeOpenRequest(message.id, (item) => ({ ...item, refusal: message.reason }));
        break;
    }
  }

  /** The requests still open, oldest first. */
  openRequests(): RequestItem[] {
    return this.rows.flatMap(({ item }) =>
      item.kind === "request" && item.outcome === null ? [item] : [],
    );
  }

  /** Adds an entry the server sent; one seen already is ignored. */
  private applyEntry(entry: Entry): void {
    const { seq, event } = entry;
    if (seq <= this.lastSeq) return;
    this.lastSeq = seq;
    const turn = this.timeline.apply(entry);
    const push = (item: Item) => this.rows.push({ key: `${this.generation}-${seq}`, seq, item, turn });
    switch (event.type) {
      case "user":
        push({ kind: "user", text: event.text, by: event.by, attachments: event.attachments });
        break;
      case "assistant": {
        const last = this.rows.at(-1);
        // A wake or review can start a new turn without adding a visible row.
        if (this.running && last?.turn === turn && last.item.kind === "assistant") {
          this.replace(this.rows.length - 1, {
            kind: "assistant",
            text: last.item.text + event.text,
          });
        } else {
          push({ kind: "assistant", text: event.text });
        }
        break;
      }
      case "thought": {
        const last = this.rows.at(-1);
        const truncated = event.truncated ?? false;
        if (this.running && last?.turn === turn && last.item.kind === "thought") {
          this.replace(this.rows.length - 1, {
            kind: "thought",
            text: last.item.text + event.text,
            truncated: last.item.truncated || truncated,
          });
        } else {
          push({ kind: "thought", text: event.text, truncated });
        }
        break;
      }
      case "tool": {
        const call = this.inCurrentTurn(
          (item) => item.kind === "tool" && item.status === "running" && item.id === event.id,
        );
        const item = call === undefined ? undefined : this.rows[call]?.item;
        if (call !== undefined && item?.kind === "tool") {
          // The call as it is now known; an end that names nothing keeps what was said.
          const detail = { ...item.detail, ...event.detail };
          this.replace(call, {
            ...item,
            title: event.title || item.title,
            status: event.state,
            ...(Object.keys(detail).length > 0 && { detail }),
          });
        } else {
          push({
            kind: "tool",
            id: event.id,
            title: event.title,
            status: event.state,
            ...(event.detail && { detail: event.detail }),
          });
        }
        break;
      }
      case "permission":
        push({
          kind: "permission",
          id: event.id,
          title: event.title,
          status: this.running ? "open" : "expired",
        });
        break;
      case "permission_answered": {
        const request = this.inCurrentTurn(
          (item) => item.kind === "permission" && item.status === "open" && item.id === event.id,
        );
        if (request !== undefined) {
          this.endPermission(request, event.allowed ? "allowed" : "refused");
        }
        break;
      }
      case "child_ended":
        push({
          kind: "child_ended",
          thread: event.thread,
          title: event.title,
          outcome: event.outcome,
        });
        break;
      case "proposal_review":
      case "woken":
        break;
      case "wakes_held":
        push({
          kind: "notice",
          text: heldNotice(event.count, event.reason ?? "budget"),
          plain: "Écris à Fronde pour recevoir la suite.",
        });
        break;
      case "turn_ended": {
        for (let index = this.rows.length - 1; index >= 0; index -= 1) {
          if (this.rows[index]?.item.kind === "user") break;
          this.endTool(index, "interrupted");
          this.endPermission(index, "expired");
        }
        const notice = TURN_NOTICES[event.outcome];
        if (notice) push({ kind: "notice", text: notice });
        break;
      }
      case "notice":
        push({ kind: "notice", text: event.text });
        break;
      case "report":
        // An earlier version published documents apart from the working folder.
        push({ kind: "notice", text: `Document publié : ${event.title}` });
        break;
      case "team_follow_up":
        break;
      case "team_result":
        push({
          kind: "team_result",
          status: event.reviewed
            ? "Vérifié par un second modèle"
            : "Non vérifié par un second modèle",
          replacement: event.replacement,
        });
        break;
      case "request":
        push({
          kind: "request",
          id: event.id,
          card: event.card,
          from: event.from,
          server: event.server ?? false,
          wokenBy: event.woken_by,
          carries: event.carries ?? 0,
          outcome: null,
          refusal: undefined,
          by: undefined,
        });
        break;
      case "request_closed":
        this.changeOpenRequest(event.id, (item) => ({
          ...item,
          outcome: event.outcome,
          refusal: undefined,
          by: event.by === this.viewer ? undefined : event.by,
        }));
        break;
      // A late answer waiting for the turn's end, or dropped by an archive: the notice logged
      // with it says so.
      case "late_answer":
      case "late_dropped":
        break;
    }
  }

  private replace(index: number, item: Item): void {
    const row = this.rows[index];
    if (row) this.rows[index] = { ...row, item };
  }

  /** The index of the newest row of the last turn that matches. */
  private inCurrentTurn(matches: (item: Item) => boolean): number | undefined {
    for (let index = this.rows.length - 1; index >= 0; index -= 1) {
      const item = this.rows[index]?.item;
      if (!item || item.kind === "user") break;
      if (matches(item)) return index;
    }
    return undefined;
  }

  private endTool(index: number, status: ToolStatus): void {
    const item = this.rows[index]?.item;
    if (item?.kind === "tool" && item.status === "running") this.replace(index, { ...item, status });
  }

  private endPermission(index: number, status: PermissionStatus): void {
    const item = this.rows[index]?.item;
    if (item?.kind === "permission" && item.status === "open") {
      this.replace(index, { ...item, status });
    }
  }

  private changeOpenRequest(id: number, change: (item: RequestItem) => RequestItem): void {
    for (let index = this.rows.length - 1; index >= 0; index -= 1) {
      const item = this.rows[index]?.item;
      if (item?.kind === "request" && item.outcome === null && item.id === id) {
        this.replace(index, change(item));
        return;
      }
    }
  }
}

/** What a turn's end says. An error is already explained by the notice logged before. */
const TURN_NOTICES: Partial<Record<TurnOutcome, string>> = {
  cancelled: "Réponse interrompue.",
  refused: "Fronde a refusé de répondre.",
  limit: "Limite d'utilisation atteinte.",
};

/** What a card says above it when the owner's message carried sub-agents' results. */
export function carriesLine(count: number): string {
  return count === 1
    ? "Ce tour transmet 1 résultat de sous-agent"
    : `Ce tour transmet ${count} résultats de sous-agents`;
}

/** What the chat says when sub-agents' results wait for the owner's next message. */
export function heldNotice(count: number, reason: HoldReason): string {
  if (typeof reason === "object") {
    const { window, used } = reason.reserve;
    const share = used === undefined ? "" : ` : ${used} %`;
    const held =
      count === 1
        ? "1 résultat de sous-agent gardé"
        : `${count} résultats de sous-agents gardés`;
    return `${held} pour ton prochain message : réserve de quota atteinte (${windowLabel(window)}${share})`;
  }
  return count === 1
    ? "1 résultat de sous-agent en attente, envoie un message pour le recevoir"
    : `${count} résultats de sous-agents en attente, envoie un message pour les recevoir`;
}
