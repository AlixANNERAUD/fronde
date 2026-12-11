// The uploads the tests answer: a stand-in for `XMLHttpRequest`.

import { vi } from "vitest";
import type { Attachment } from "./protocol/generated";

export class FakeUpload {
  static all: FakeUpload[] = [];

  static install(): void {
    FakeUpload.all = [];
    vi.stubGlobal("XMLHttpRequest", FakeUpload);
  }

  url = "";
  body: File | undefined;
  status = 0;
  responseText = "";
  responseTypeHeader: string | null = null;
  aborted = false;
  upload: { onprogress: ((event: unknown) => void) | null } = { onprogress: null };
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onabort: (() => void) | null = null;

  open(_method: string, url: string): void {
    this.url = url;
  }

  send(body: File): void {
    this.body = body;
    FakeUpload.all.push(this);
  }

  getResponseHeader(name: string): string | null {
    return name.toLowerCase() === "content-type" ? this.responseTypeHeader : null;
  }

  abort(): void {
    this.aborted = true;
    this.onabort?.();
  }

  progress(loaded: number, total: number): void {
    this.upload.onprogress?.({ lengthComputable: true, loaded, total });
  }

  /** Keeps the file under `id`, as the server would. */
  keep(id: string, media_type = "application/octet-stream"): Attachment {
    const file = { id, name: this.body!.name, media_type, size: this.body!.size };
    this.status = 201;
    this.responseText = JSON.stringify(file);
    this.onload?.();
    return file;
  }

  refuse(status: number): void {
    this.status = status;
    this.onload?.();
  }
}
