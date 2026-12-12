// `POST /ws/attachments`, with the progress that `fetch` does not tell.

import { UploadFailure, type Upload, type UploadError } from "./model/files";
import type { Attachment } from "./protocol/generated";

function failureReason(request: XMLHttpRequest): UploadError {
  if (request.status === 401) return "signed_out";
  if (request.status === 408) return "timeout";
  if (request.status === 413) return "too_large";
  if (request.status !== 429) return "failed";

  // The node distinguishes its two limits only by these exact replies. Never show a proxy's text.
  const type = request.getResponseHeader("Content-Type")?.split(";", 1)[0]?.trim().toLowerCase();
  if (type !== "text/plain") return "rate_limited";
  switch (request.responseText) {
    case "Trop de téléversements en cours. Attends que l’un se termine, puis réessaie.":
      return "in_progress";
    case "Trop de fichiers en attente. Envoie ou retire les fichiers déjà ajoutés. Ceux d’une page rechargée comptent jusqu’à leur expiration, au plus 24 heures.":
      return "pending_limit";
    default:
      return "rate_limited";
  }
}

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
      reject(new UploadFailure(failureReason(request)));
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
