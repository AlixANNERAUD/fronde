// `POST /ws/attachments`, with the progress that `fetch` does not tell.

import { UploadFailure, type Upload } from "./model/files";
import type { Attachment } from "./protocol/generated";

export const upload: Upload = (file, onProgress) => {
  const request = new XMLHttpRequest();
  const done = new Promise<Attachment>((resolve, reject) => {
    request.upload.onprogress = (event) => {
      if (event.lengthComputable && event.total > 0) onProgress(event.loaded / event.total);
    };
    request.onload = () => {
      if (request.status === 201) {
        try {
          resolve(JSON.parse(request.responseText) as Attachment);
        } catch {
          reject(new UploadFailure("failed"));
        }
        return;
      }
      if (request.status === 429) {
        const type = request.getResponseHeader("Content-Type")?.split(";", 1)[0]?.trim().toLowerCase();
        const message = type === "text/plain" && request.responseText.trim();
        reject(new UploadFailure("failed", message || "Trop de fichiers à envoyer. Réessaie plus tard."));
        return;
      }
      const reason = { 413: "too_large", 401: "signed_out" } as const;
      reject(new UploadFailure(reason[request.status as 413 | 401] ?? "failed"));
    };
    request.onerror = () => reject(new UploadFailure("failed"));
    request.onabort = () => reject(new UploadFailure("failed"));
    request.open("POST", `/ws/attachments?name=${encodeURIComponent(file.name)}`);
    request.send(file);
  });
  return { done, abort: () => request.abort() };
};

export function discardUpload(id: string): void {
  // If the request fails, the server still expires the unsent file.
  void fetch(`/ws/attachments/${encodeURIComponent(id)}`, { method: "DELETE" }).catch(() => {});
}
