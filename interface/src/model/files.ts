// The files of one chat's message being written: each is uploaded as soon as it is added, and the
// message names the ids the server gave. A draft outlives the composer, so that an upload goes on
// while the page shows another thread.

import { INLINE_IMAGE_TYPES, MAX_ATTACHMENTS, type Attachment } from "../protocol/generated";
import { formatSize } from "./size";

/** Why an upload was refused: `too_large`, or anything else. */
export class UploadFailure extends Error {
  constructor(readonly reason: "too_large" | "signed_out" | "failed") {
    super(reason);
  }
}

export type Uploading = { done: Promise<Attachment>; abort: () => void };

export type Upload = (file: File, onProgress: (fraction: number) => void) => Uploading;

export type DraftFile = {
  key: number;
  name: string;
  size: number;
  /** An address of the page's own copy, for an image. */
  preview: string | undefined;
  /** From 0 to 1, while it uploads. */
  progress: number;
  /** The server's, once uploaded. */
  sent: Attachment | undefined;
  /** Why the upload failed, in French. */
  error: string | undefined;
};

export class DraftFiles {
  items: readonly DraftFile[] = [];
  /** Why the last files added were left out, in French. */
  notice: string | undefined;
  private version = 0;
  private next = 0;
  private readonly aborts = new Map<number, () => void>();
  private readonly listeners = new Set<() => void>();

  constructor(private readonly upload: Upload) {}

  readonly subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  readonly snapshot = () => this.version;

  get uploading(): boolean {
    return this.items.some((item) => !item.sent && !item.error);
  }

  get failed(): boolean {
    return this.items.some((item) => item.error !== undefined);
  }

  /** The files the server has, in the order added. */
  attachments(): Attachment[] {
    return this.items.flatMap((item) => (item.sent ? [item.sent] : []));
  }

  /** Adds `files` and uploads them; `limit` is the most bytes one may have, when known. */
  add(files: readonly File[], limit?: number): void {
    const left: string[] = [];
    let excess = false;
    for (const file of files) {
      if (limit !== undefined && file.size > limit) {
        left.push(`« ${file.name} » dépasse ${formatSize(limit)}.`);
      } else if (this.items.length >= MAX_ATTACHMENTS) {
        excess = true;
      } else {
        this.start(file);
      }
    }
    if (excess) left.push(`${MAX_ATTACHMENTS} fichiers au plus par message.`);
    this.notice = left.length > 0 ? left.join(" ") : undefined;
    this.changed();
  }

  remove(key: number): void {
    this.aborts.get(key)?.();
    this.aborts.delete(key);
    this.release(this.items.find((item) => item.key === key));
    this.items = this.items.filter((item) => item.key !== key);
    this.notice = undefined;
    this.changed();
  }

  /** Empties the draft, once its message went out. */
  clear(): void {
    for (const abort of this.aborts.values()) abort();
    this.aborts.clear();
    for (const item of this.items) this.release(item);
    this.items = [];
    this.notice = undefined;
    this.changed();
  }

  private start(file: File): void {
    const key = ++this.next;
    const image = INLINE_IMAGE_TYPES.includes(file.type) && typeof URL.createObjectURL === "function";
    const preview = image ? URL.createObjectURL(file) : undefined;
    this.items = [
      ...this.items,
      { key, name: file.name, size: file.size, preview, progress: 0, sent: undefined, error: undefined },
    ];
    const uploading = this.upload(file, (progress) => this.update(key, { progress }));
    this.aborts.set(key, uploading.abort);
    uploading.done.then(
      (sent) => this.update(key, { sent, progress: 1 }),
      (error: unknown) => {
        const reason = error instanceof UploadFailure ? error.reason : "failed";
        const message = {
          too_large: `« ${file.name} » est trop volumineux.`,
          signed_out: "Reconnecte-toi, puis ajoute le fichier de nouveau.",
          failed: `L’envoi de « ${file.name} » a échoué : retire-le puis ajoute-le de nouveau.`,
        }[reason];
        this.update(key, { error: message });
      },
    );
  }

  private update(key: number, change: Partial<DraftFile>): void {
    // Removed meanwhile: nothing to say.
    if (!this.items.some((item) => item.key === key)) return;
    this.items = this.items.map((item) => (item.key === key ? { ...item, ...change } : item));
    this.changed();
  }

  private release(item: DraftFile | undefined): void {
    if (item?.preview) URL.revokeObjectURL(item.preview);
  }

  private changed(): void {
    this.version += 1;
    for (const listener of this.listeners) listener();
  }
}
