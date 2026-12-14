// The files of one chat's message being written: each is uploaded as soon as it is added, and the
// message names the ids the server gave. A draft outlives the composer, so that an upload goes on
// while the page shows another thread.

import { INLINE_IMAGE_TYPES, MAX_ATTACHMENTS, type Attachment } from "../protocol/generated";

/**
 * Whether the composer can paste the files without discarding text: each line of the text is
 * empty or names one of the files, alone or at the end of a path or a `file:` address.
 */
export function pasteFiles(files: readonly Pick<File, "name">[], plainText: string): boolean {
  return files.length > 0 && plainText.split(/\r\n?|\n/).every(
    (line) => line.trim() === "" || files.some((file) => names(line, file.name)),
  );
}

function names(line: string, name: string): boolean {
  const forms = [line];
  try {
    forms.push(decodeURIComponent(line));
  } catch {
    // Not percent-encoded: the line as it is.
  }
  // A whole name, alone or after a path without spaces: "Voir a.txt", "data.txt" and
  // "Voir /home/user/a.txt" do not name "a.txt", so their text stays.
  return forms.some(
    (form) => form.endsWith(name) && /^(?:\S*[/\\])?$/.test(form.slice(0, -name.length)),
  );
}

/** Why an upload was refused. */
export type UploadError = "too_large" | "signed_out" | "timeout" | "in_progress" | "pending_limit" | "rate_limited" | "failed";

export class UploadFailure extends Error {
  constructor(readonly reason: UploadError) {
    super(reason);
  }
}

export type Uploading = { done: Promise<Attachment>; abort: () => void };

export type Upload = (file: File, onProgress: (fraction: number) => void) => Uploading;

/** Files left out before upload, with the size limit in effect when they were added. */
export type FileNotice = { type: "too_large"; name: string; limit: number } | { type: "too_many" };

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
  error: UploadError | undefined;
};

export class DraftFiles {
  items: readonly DraftFile[] = [];
  notices: readonly FileNotice[] = [];
  private version = 0;
  private next = 0;
  private readonly aborts = new Map<number, () => void>();
  private readonly listeners = new Set<() => void>();

  constructor(
    private readonly upload: Upload,
    private readonly discard: (id: string) => void,
  ) {}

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
    const left: FileNotice[] = [];
    let excess = false;
    for (const file of files) {
      if (limit !== undefined && file.size > limit) {
        left.push({ type: "too_large", name: file.name, limit });
      } else if (this.items.length >= MAX_ATTACHMENTS) {
        excess = true;
      } else {
        this.start(file);
      }
    }
    if (excess) left.push({ type: "too_many" });
    this.notices = left;
    this.changed();
  }

  remove(key: number): void {
    const item = this.items.find((item) => item.key === key);
    if (item?.sent) this.discard(item.sent.id);
    this.aborts.get(key)?.();
    this.aborts.delete(key);
    this.release(item);
    this.items = this.items.filter((item) => item.key !== key);
    this.notices = [];
    this.changed();
  }

  /** Empties the draft, once its message went out. */
  clear(): void {
    for (const abort of this.aborts.values()) abort();
    this.aborts.clear();
    for (const item of this.items) this.release(item);
    this.items = [];
    this.notices = [];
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
      (sent) => {
        this.aborts.delete(key);
        const item = this.items.find((item) => item.key === key);
        if (!item) return this.discard(sent.id);
        // The browser guessed from the file type. The node checked its bytes.
        const image = INLINE_IMAGE_TYPES.includes(sent.media_type);
        if (!image) this.release(item);
        this.update(key, { sent, progress: 1, preview: image ? item.preview : undefined });
      },
      (error: unknown) => {
        this.aborts.delete(key);
        this.update(key, { error: error instanceof UploadFailure ? error.reason : "failed" });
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
