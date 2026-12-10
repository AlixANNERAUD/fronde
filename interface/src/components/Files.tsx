// Files in the chat: the chips of the message being written, and those a sent message shows.

import { formatSize } from "../model/size";
import type { DraftFile } from "../model/files";
import { INLINE_IMAGE_TYPES, type Attachment } from "../protocol/generated";
import { FileText, X } from "./icons";
import { cn } from "./primitives";

const CHIP = "flex min-w-0 max-w-full items-center gap-2 rounded-md border bg-background p-1 text-xs";

/** The files of the message being written, each with a button that removes it. */
export function DraftChips({ files, onRemove }: { files: readonly DraftFile[]; onRemove: (key: number) => void }) {
  return (
    <ul aria-label="Fichiers à envoyer" className="flex flex-wrap gap-2 px-2 pt-2">
      {files.map((file) => (
        <li key={file.key} className={cn(CHIP, "max-w-64", file.error !== undefined && "border-destructive")}>
          {file.preview ? (
            <img src={file.preview} alt="" className="size-10 shrink-0 rounded-sm object-cover" />
          ) : (
            <FileText className="ml-1 size-4 shrink-0" />
          )}
          <span className="flex min-w-0 flex-col">
            <span className="truncate">{file.name}</span>
            {file.error !== undefined ? (
              <span role="alert" className="text-destructive">
                {file.error}
              </span>
            ) : file.sent ? (
              <span className="text-muted-foreground">{formatSize(file.size)}</span>
            ) : (
              <progress aria-label={`Envoi de ${file.name}`} value={file.progress} max={1} className="h-1.5 w-24" />
            )}
          </span>
          <button
            type="button"
            aria-label={`Retirer ${file.name}`}
            onClick={() => onRemove(file.key)}
            className="flex size-11 shrink-0 items-center justify-center rounded-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 md:size-7"
          >
            <X className="size-4" />
          </button>
        </li>
      ))}
    </ul>
  );
}

const address = (file: Attachment) => `/ws/attachments/${file.id}`;

/** The files a message carried: images as pictures, other files as downloads. */
export function SentFiles({ files }: { files: readonly Attachment[] }) {
  return (
    <ul aria-label="Pièces jointes" className="flex max-w-[80%] flex-wrap justify-end gap-2">
      {files.map((file) => (
        <li key={file.id} className="max-w-full min-w-0">
          {INLINE_IMAGE_TYPES.includes(file.media_type) ? (
            <a
              href={address(file)}
              target="_blank"
              rel="noopener"
              className="block rounded-xl outline-none focus-visible:ring-[3px] focus-visible:ring-ring/50"
            >
              <img
                src={address(file)}
                alt={file.name}
                loading="lazy"
                className="max-h-48 max-w-full rounded-xl border object-contain"
              />
            </a>
          ) : (
            <a
              href={address(file)}
              download={file.name}
              className={cn(
                CHIP,
                "min-h-11 px-3 underline-offset-2 outline-none hover:underline focus-visible:ring-[3px] focus-visible:ring-ring/50",
              )}
            >
              <FileText className="size-4 shrink-0" />
              <span className="truncate">{file.name}</span>
              <span className="shrink-0 text-muted-foreground">{formatSize(file.size)}</span>
            </a>
          )}
        </li>
      ))}
    </ul>
  );
}
