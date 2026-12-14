// Files in the chat: the chips of the message being written, and those a sent message shows.

import { useLanguage } from "../Language";
import type { DraftFile, FileNotice } from "../model/files";
import { formatSize } from "../model/size";
import { INLINE_IMAGE_TYPES, MAX_ATTACHMENTS, type Attachment } from "../protocol/generated";
import { FileText, X } from "./icons";
import { cn } from "./primitives";

const CHIP = "flex min-w-0 max-w-full items-center gap-2 rounded-md border bg-background p-1 text-xs";

export function FileNotices({ notices }: { notices: readonly FileNotice[] }) {
  const { language, t } = useLanguage();
  return (
    <p role="alert" className="px-3 pt-2 text-xs wrap-anywhere text-destructive">
      {notices.map((notice) => notice.type === "too_many"
        ? t.fileCountLimit(MAX_ATTACHMENTS)
        : t.fileSizeLimit(notice.name, formatSize(notice.limit, language))).join(" ")}
    </p>
  );
}

/** The files of the message being written, each with a button that removes it. */
export function DraftChips({ files, onRemove }: { files: readonly DraftFile[]; onRemove: (key: number) => void }) {
  const { language, t } = useLanguage();
  return (
    <ul aria-label={t.filesToSend} className="draft-files flex flex-wrap gap-2 px-2 pt-2">
      {files.map((file) => {
        const binary = file.sent?.media_type === "application/octet-stream";
        return (
          <li key={file.key} className={cn(CHIP, "max-w-64", binary && "gap-0 pr-0", file.error !== undefined && "border-destructive")}>
            {file.preview ? (
              <img src={file.preview} alt="" className="size-10 shrink-0 rounded-sm object-cover" />
            ) : !binary && (
              <FileText className="ml-1 size-4 shrink-0" />
            )}
            <span className={cn(
              "flex min-w-0 flex-col",
              binary && "grid grid-cols-[minmax(0,1fr)_auto] gap-x-1 leading-[1.2]",
            )}>
              <span className="truncate">{file.name}</span>
              {file.error !== undefined ? (
                <span role="alert" className="wrap-anywhere text-destructive">
                  {t.uploadError[file.error](file.name)}
                </span>
              ) : file.sent ? (
                <span className="text-muted-foreground">{formatSize(file.size, language)}</span>
              ) : (
                <progress aria-label={t.uploadingFile(file.name)} value={file.progress} max={1} className="h-1.5 w-24" />
              )}
              {binary && <span className="col-span-2 wrap-anywhere text-muted-foreground">{t.attachedAsFile}</span>}
            </span>
            <button
              type="button"
              aria-label={t.removeFile(file.name)}
              onClick={() => onRemove(file.key)}
              className="flex size-11 shrink-0 items-center justify-center rounded-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 md:size-7"
            >
              <X className="size-4" />
            </button>
          </li>
        );
      })}
    </ul>
  );
}

const address = (file: Attachment) => `/ws/attachments/${file.id}`;

/** The files a message carried: images as pictures, other files as downloads. */
export function SentFiles({ files }: { files: readonly Attachment[] }) {
  const { language, t } = useLanguage();
  return (
    <ul aria-label={t.attachments} className="flex max-w-[80%] flex-wrap justify-end gap-2">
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
              <span className="truncate">{file.name}</span>{" "}
              <span className="shrink-0 text-muted-foreground">{formatSize(file.size, language)}</span>
            </a>
          )}
        </li>
      ))}
    </ul>
  );
}
