// The side panel's tab of the files of a thread's working folder: a tree, and the file chosen in
// it. Nothing watches the folder: the button refreshes.

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useLanguage } from "../../Language";
import { fileUrl, type Folder, type Listed } from "../../model/folder";
import { folderDisplay } from "../../model/folderDisplay";
import { nameOf } from "../../model/paths";
import { formatSize } from "../../model/size";
import type { FileEntry } from "../../protocol/generated";
import { ArrowLeft, ChevronRight, Download, FileText, Folder as FolderIcon, Plus, RefreshCw, X } from "../icons";
import { ICON_LINK } from "../PlaceLink";
import { cn, Spinner } from "../primitives";
import { FileViewer } from "./FileViewer";

// Forced colours suppress the ring, but keep the keyboard outline.
const TAB_BUTTON = cn(ICON_LINK, "focus-visible:outline-hidden focus-visible:outline-offset-0");

type Props = { folder: Folder; limitedTo?: string[]; ready?: () => boolean } & (
  | { file: string | undefined; onOpen: (path?: string) => void; onTab?: (path: string) => void; onClose?: never }
  | { file: string; onClose: () => void; onOpen?: never; onTab?: never }
);

export function FilesTab({ folder, file, onOpen, onTab, onClose, limitedTo, ready }: Props) {
  const { t } = useLanguage();
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(() => new Set());
  const [refreshed, setRefreshed] = useState(0);
  const preview = useRef<HTMLDivElement>(null);
  const previous = useRef(file);
  const heading = useRef<HTMLHeadingElement>(null);
  // Choosing a file hides its button. Keep the keyboard in the panel during the request,
  // but leave the selected tab alone when restoring a file on mount.
  useLayoutEffect(() => {
    if (file === previous.current) return;
    previous.current = file;
    if (file !== undefined) preview.current?.focus();
    // Returning removes the focused control. Resume at the folder heading, unless focus stayed elsewhere.
    else if (document.activeElement === document.body) heading.current?.focus();
  }, [file]);
  const refresh = () => {
    if (ready && !ready()) return;
    if (onOpen) folder.forget();
    setRefreshed((count) => count + 1);
  };
  const toggle = (path: string) => {
    const next = new Set(expanded);
    if (!next.delete(path)) next.add(path);
    setExpanded(next);
  };
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex h-11 shrink-0 items-center gap-1 border-b px-2">
        {onClose && (
          <button type="button" aria-label={t.closeFileTab(file)} title={t.closeFileTab(file)} className={TAB_BUTTON} onClick={onClose}>
            <X />
          </button>
        )}
        {file !== undefined && onOpen && (
          <button type="button" aria-label={t.backToList} className={ICON_LINK} onClick={() => onOpen(undefined)}>
            <ArrowLeft />
          </button>
        )}
        <h2
          ref={heading}
          tabIndex={file === undefined ? -1 : undefined}
          className="min-w-0 flex-1 truncate px-2 text-sm font-semibold"
          title={file ?? folder.root}
        >
          {file === undefined ? t.folder : onClose ? file : nameOf(file)}
        </h2>
        {file !== undefined && <OpenFileTab path={file} onTab={onTab} limitedTo={limitedTo} />}
        {file !== undefined && (
          <a
            href={fileUrl(folder.thread, file, true)}
            download={nameOf(file)}
            aria-label={t.download}
            className={ICON_LINK}
          >
            <Download />
          </a>
        )}
        <button type="button" aria-label={t.refresh} className={ICON_LINK} onClick={refresh}>
          <RefreshCw />
        </button>
      </div>
      {onTab && limitedTo && (file === undefined || !limitedTo.includes(file)) && (
        <p role="status" className="shrink-0 px-4 py-1 text-xs text-muted-foreground">{t.fileTabsFull}</p>
      )}
      {/* Kept while a file shows, so that the list comes back as it was. */}
      {onOpen && (
        <div hidden={file !== undefined} className="min-h-0 flex-1 overflow-auto p-2">
          <Branch folder={folder} path="" refreshed={refreshed} expanded={expanded} toggle={toggle}
            onOpen={onOpen} onTab={onTab} limitedTo={limitedTo} />
        </div>
      )}
      {file !== undefined && (
        <div ref={preview} tabIndex={-1} role="group" aria-label={nameOf(file)} className="min-h-0 flex-1">
          <FileViewer key={`${file}\n${refreshed}`} folder={folder} path={file} focusFrom={preview} ready={ready} />
        </div>
      )}
    </div>
  );
}

type BranchProps = {
  folder: Folder;
  path: string;
  refreshed: number;
  expanded: ReadonlySet<string>;
  toggle: (path: string) => void;
  onOpen: (path: string) => void;
  onTab?: (path: string) => void;
  limitedTo?: string[];
};

const ROW =
  "flex min-h-11 w-full min-w-0 items-center gap-2 rounded-sm px-2 text-left text-sm md:min-h-8";
const BUTTON_ROW = `${ROW} cursor-pointer outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50`;

/** One directory's entries; an open sub-directory holds its own. */
function Branch(props: BranchProps) {
  const { language, t } = useLanguage();
  const labels = folderDisplay[language];
  const { folder, path, refreshed } = props;
  const [listed, setListed] = useState<Listed>();
  useEffect(() => {
    let shown = true;
    void folder.list(path).then((result) => {
      if (shown) setListed(result);
    });
    return () => {
      shown = false;
    };
  }, [folder, path, refreshed]);

  if (!listed) {
    return (
      <p role="status" className="p-2">
        <Spinner />
        <span className="sr-only">{t.loading}</span>
      </p>
    );
  }
  if ("error" in listed) {
    return (
      <p role="alert" className="p-2 text-sm">
        {labels.unreadable}
      </p>
    );
  }
  const { entries, truncated } = listed.listing;
  if (entries.length === 0) return <p className="p-2 text-sm text-muted-foreground">{labels.empty}</p>;
  return (
    <ul>
      {entries.map((entry) => (
        <li key={entry.name}>
          <Row {...props} entry={entry} />
        </li>
      ))}
      {truncated && <li className="p-2 text-sm text-muted-foreground">{labels.incomplete}</li>}
    </ul>
  );
}

function OpenFileTab({ path, onTab, limitedTo }: Pick<BranchProps, "path" | "onTab" | "limitedTo">) {
  const { t } = useLanguage();
  if (!onTab) return null;
  return (
    <button
      type="button"
      className={cn(TAB_BUTTON, "text-muted-foreground disabled:opacity-40")}
      disabled={limitedTo !== undefined && !limitedTo.includes(path)}
      title={t.openFileTab}
      aria-label={t.openFileTab}
      aria-description={path}
      onClick={() => onTab(path)}
    >
      <Plus />
    </button>
  );
}

function Row({ entry, ...props }: BranchProps & { entry: FileEntry }) {
  const { language } = useLanguage();
  const labels = folderDisplay[language];
  const path = props.path ? `${props.path}/${entry.name}` : entry.name;
  const name = <span className="min-w-0 flex-1 truncate">{entry.name}</span>;
  if (entry.kind === "folder") {
    const open = props.expanded.has(path);
    return (
      <>
        <button type="button" aria-expanded={open} className={BUTTON_ROW} onClick={() => props.toggle(path)}>
          <ChevronRight className={cn("size-4 shrink-0", open && "rotate-90")} />
          <FolderIcon className="size-4 shrink-0" />
          {name}
        </button>
        {open && (
          <div className="pl-4">
            <Branch {...props} path={path} />
          </div>
        )}
      </>
    );
  }
  if (entry.kind !== "file") {
    return (
      <p className={cn(ROW, "text-muted-foreground")}>
        <FileText className="ml-6 size-4 shrink-0" />
        {name}
        <span className="shrink-0 text-xs">{entry.kind === "link" ? labels.link : labels.special}</span>
      </p>
    );
  }
  return (
    <div className="flex items-center">
      <button type="button" className={BUTTON_ROW} onClick={() => props.onOpen(path)}>
        <FileText className="ml-6 size-4 shrink-0" />
        {name}
        <span className="shrink-0 text-xs text-muted-foreground">{formatSize(entry.size, language)}</span>
        {entry.modified && (
          <time className="shrink-0 text-xs text-muted-foreground max-sm:hidden" dateTime={entry.modified}>
            {labels.modified.format(new Date(entry.modified))}
          </time>
        )}
      </button>
      <OpenFileTab path={path} onTab={props.onTab} limitedTo={props.limitedTo} />
    </div>
  );
}
