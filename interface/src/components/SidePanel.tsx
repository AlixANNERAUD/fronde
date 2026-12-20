// The panel on the right of the conversation, with a tab for each kind of viewer: over the whole
// screen on a narrow one. A new viewer is one more entry in `tabs`. This browser remembers the
// width that the reader gave it.

import {
  Activity, useId, useLayoutEffect, useRef, useState, useSyncExternalStore,
  type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode,
} from "react";
import { useLanguage } from "../Language";
import { FileText, Folder, X } from "./icons";
import { ICON_LINK } from "./PlaceLink";
import { Button, cn, Input } from "./primitives";
import "./workspace-side-panel.css";

// Viewers must not take focus on mount or after a request: the reader may already be typing.
export type Tab = {
  id: string;
  label: string;
  title?: string;
  content: ReactNode;
  /** Suspend the viewer's effects but keep its state while another tab shows. */
  retain?: boolean;
  onClose?: () => void;
};

export type PanelShortcut = { tab: string; from: HTMLElement };

type Props = {
  tabs: Tab[];
  active: string;
  covered?: boolean | undefined;
  /** One explicit header action, even when it opens the same tab again. */
  shortcut?: PanelShortcut;
  onSelect: (id: string) => void;
  onClose: () => void;
};

const WIDTH = "fronde.panel.width";
const NARROWEST = 360;
const CENTER_MIN = 360;
const DEFAULT_WIDTH = 540;
const STEP = 32;
const NARROW = "(width <= 980px)";

function subscribeToViewport(update: () => void): () => void {
  const media = matchMedia(NARROW);
  media.addEventListener("change", update);
  window.addEventListener("resize", update);
  return () => {
    media.removeEventListener("change", update);
    window.removeEventListener("resize", update);
  };
}

const desktopWidth = () => matchMedia(NARROW).matches ? 0 : window.innerWidth;

function storedWidth(): number | undefined {
  try {
    const width = Number(localStorage.getItem(WIDTH));
    return Number.isFinite(width) && width > 0 ? Math.max(NARROWEST, width) : undefined;
  } catch {
    return undefined;
  }
}

function store(width: number): void {
  try {
    localStorage.setItem(WIDTH, String(width));
  } catch {
    // A browser that keeps nothing: the width lasts as long as the panel.
  }
}

export function SidePanel({ tabs, active, covered, shortcut, onSelect, onClose }: Props) {
  const { t, language } = useLanguage();
  const label = language === "fr" ? "Largeur du panneau" : "Panel width";
  const resizeHelp = language === "fr" ? "Faire glisser ou cliquer pour saisir la largeur" : "Drag or click to enter the width";
  const [preferred, setPreferred] = useState(storedWidth);
  const [editor, setEditor] = useState<{ draft?: string }>();
  const [focusedTab, setFocusedTab] = useState<string>();
  const panel = useRef<HTMLDialogElement>(null);
  const handle = useRef<HTMLDivElement>(null);
  const dragStart = useRef<number | null>(null);
  const pressedBackdrop = useRef(false);
  const closeButton = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement>(null);
  const modality = useRef<boolean>(undefined);
  const id = useId();
  const viewport = useSyncExternalStore(subscribeToViewport, desktopWidth);
  const [rowWidth, setRowWidth] = useState<number>();
  useLayoutEffect(() => {
    const row = panel.current?.closest(".workspace-frame");
    const center = row?.querySelector(".chat-page");
    if (!row || !center) return;
    const measure = () => {
      const rail = row.querySelector(".workspace-sidebar");
      const width = row.getBoundingClientRect().width - (rail?.getBoundingClientRect().width ?? 0);
      if (width > 0) setRowWidth(width);
    };
    measure();
    // The width can change when someone resizes or collapses the left rail without resizing the window.
    const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(measure);
    observer?.observe(center);
    return () => observer?.disconnect();
  }, [viewport]);
  const room = rowWidth ?? viewport;
  // At large text or a user's wide rail, don't leave less room than two usable columns.
  const narrow = viewport === 0 || room < CENTER_MIN + NARROWEST;
  const widest = Math.max(NARROWEST, Math.min(Math.floor(viewport * 0.7), Math.floor(room) - CENTER_MIN));
  const clamp = (wanted: number) => Math.round(Math.max(NARROWEST, Math.min(wanted, widest)));
  // A smaller window constrains the visible width, not the reader's preference.
  const width = clamp(preferred ?? DEFAULT_WIDTH);
  useLayoutEffect(() => {
    // When the window changes, follow the visible edge unless the reader has a valid edit.
    setEditor((edit) => {
      if (edit?.draft === undefined) return edit;
      const pixels = Number(edit.draft);
      return Number.isInteger(pixels) && pixels >= NARROWEST && pixels <= widest ? edit : {};
    });
  }, [widest]);
  useLayoutEffect(() => {
    const dialog = panel.current;
    if (!dialog || covered || modality.current === narrow) return;
    const before = document.activeElement;
    const wasInside = dialog.contains(before);
    // At the mobile breakpoint the hidden resize handle can lose focus to the body.
    if (!wasInside && before instanceof HTMLElement && before !== document.body) opener.current = before;
    if (dialog.open) dialog.close();
    if (narrow) {
      setEditor(undefined);
      dialog.showModal();
    } else dialog.show();
    modality.current = narrow;
    if (wasInside && before instanceof HTMLElement) before.focus();
    if (!wasInside || document.activeElement !== before) {
      (dialog.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]') ?? closeButton.current)?.focus();
    }
  }, [narrow, covered]);
  const dismiss = () => {
    const restore = panel.current?.contains(document.activeElement);
    panel.current?.close();
    onClose();
    if (restore && opener.current?.isConnected) opener.current.focus();
  };
  useLayoutEffect(() => {
    const dialog = panel.current;
    return () => {
      // The session may end while a temporary tab has focus, without a click on Close.
      if (!dialog?.contains(document.activeElement)) return;
      dialog.close();
      modality.current = undefined;
      if (opener.current?.isConnected) opener.current.focus();
    };
  }, []);
  const resize = (wanted: number) => {
    const next = clamp(wanted);
    if (narrow || next === width) return;
    setPreferred(next);
    store(next);
  };
  const drag = (event: PointerEvent<HTMLDivElement>) => {
    if (!panel.current || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    // A click can move a few pixels. A drag must not open the width editor on release.
    if (dragStart.current !== null && Math.abs(event.clientX - dragStart.current) < 4) return;
    dragStart.current = null;
    // The panel ends at the window's right edge: its left edge follows the pointer.
    resize(panel.current.getBoundingClientRect().right - event.clientX);
  };
  const finishEdit = () => {
    setEditor(undefined);
    handle.current?.focus();
  };
  const resizeKey = (event: KeyboardEvent) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === "Enter") {
      event.preventDefault();
      setEditor({});
      return;
    }
    const next = {
      ArrowLeft: width + STEP,
      ArrowRight: width - STEP,
      Home: NARROWEST,
      End: widest,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    resize(next);
  };
  const shown = tabs.find((tab) => tab.id === active) ?? tabs[0];
  const stop = tabs.some((tab) => tab.id === focusedTab) ? focusedTab : shown?.id;
  const tabId = (tab: string) => `${id}-tab-${tab}`;
  const contentId = (tab: string) => `${id}-content-${tab}`;
  useLayoutEffect(() => {
    if (!shortcut || document.activeElement !== shortcut.from) return;
    const target = document.getElementById(tabId(shortcut.tab));
    if (target?.getAttribute("aria-selected") === "true") target.focus();
  }, [shortcut]);
  // An update can also remove the focused, inactive tab. Never take focus from the draft.
  const previous = useRef(shown?.id);
  useLayoutEffect(() => {
    const lost = focusedTab && focusedTab !== stop;
    if (!shown || (shown.id === previous.current && !lost)) return;
    previous.current = shown.id;
    if (document.activeElement === document.body || panel.current?.contains(document.activeElement)) {
      document.getElementById(tabId(shown.id))?.focus();
    }
  }, [shown?.id, focusedTab, stop]);
  const tabKey = (event: KeyboardEvent, index: number) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    const close = tabs[index]?.onClose;
    if (close && event.key === "Delete") {
      event.preventDefault();
      // Closing moves focus to another tab before the reader releases Delete.
      if (event.repeat) return;
      if (shown && shown !== tabs[index]) document.getElementById(tabId(shown.id))?.focus();
      close();
      return;
    }
    const next = {
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      ArrowRight: (index + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    const tab = tabs[next];
    if (tab) document.getElementById(tabId(tab.id))?.focus();
  };
  return (
    <dialog
      ref={panel}
      id={id}
      aria-label={t.sidePanel}
      aria-modal={narrow || undefined}
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onPointerDown={(event) => {
        const bounds = event.currentTarget.getBoundingClientRect();
        pressedBackdrop.current = narrow && event.target === event.currentTarget &&
          (event.clientX < bounds.left || event.clientX >= bounds.right ||
           event.clientY < bounds.top || event.clientY >= bounds.bottom);
      }}
      onClick={(event) => {
        if (pressedBackdrop.current && event.target === event.currentTarget) dismiss();
        pressedBackdrop.current = false;
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.repeat && !event.defaultPrevented && !event.nativeEvent.isComposing) {
          event.preventDefault();
          dismiss();
        }
      }}
      style={narrow ? undefined : ({ "--panel-width": `${width}px` } as CSSProperties)}
      className="workspace-side-panel m-0 flex h-dvh max-h-none min-w-0 max-w-none flex-col bg-background text-foreground not-open:hidden pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]"
    >
      <div
        ref={handle}
        role="separator"
        aria-orientation="vertical"
        aria-label={label}
        title={resizeHelp}
        aria-controls={id}
        aria-keyshortcuts="ArrowLeft ArrowRight Home End Enter"
        aria-valuemin={NARROWEST}
        aria-valuemax={widest}
        aria-valuenow={width}
        aria-valuetext={`${width} px`}
        tabIndex={0}
        hidden={narrow}
        onPointerDown={(event) => {
          if (event.button !== 0) return;
          event.preventDefault();
          dragStart.current = event.clientX;
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={drag}
        onClick={(event) => {
          if (dragStart.current !== null || event.detail === 0) setEditor({});
        }}
        onKeyDown={resizeKey}
        className="workspace-panel-grip"
      />
      {editor && !narrow && (
        <form
          className="absolute top-1/2 left-4 z-20 flex -translate-y-1/2 items-center gap-2 rounded-lg border bg-popover p-2 text-sm text-popover-foreground shadow-md"
          onSubmit={(event) => {
            event.preventDefault();
            resize(Number(new FormData(event.currentTarget).get("width")));
            finishEdit();
          }}
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) setEditor(undefined);
          }}
          onKeyDown={(event) => {
            if (event.key !== "Escape") return;
            event.preventDefault();
            finishEdit();
          }}
        >
          <Input
            type="number"
            name="width"
            aria-label={`${label} (px)`}
            min={NARROWEST}
            max={widest}
            value={editor.draft ?? width}
            onChange={(event) => setEditor({ draft: event.currentTarget.value })}
            required
            autoFocus
            onFocus={(event) => event.currentTarget.select()}
            className="w-24 border-muted-foreground focus-visible:outline-hidden focus-visible:ring-muted-foreground"
          />
          px
          <Button
            type="submit"
            size="small"
            className="focus-visible:outline-hidden focus-visible:ring-muted-foreground"
            // Some browsers blur the input without focusing the button, dismissing the form before submit.
            onMouseDown={(event) => event.preventDefault()}
          >
            OK
          </Button>
        </form>
      )}
      <header className="workspace-panel-header">
        <div
          role="tablist"
          aria-label={t.panelViews}
          className="workspace-panel-tabs flex min-w-0 flex-1 items-center gap-1 overflow-x-auto p-1"
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) setFocusedTab(undefined);
          }}
        >
          {tabs.map((tab, index) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              title={tab.title}
              aria-keyshortcuts={tab.onClose ? "Delete" : undefined}
              id={tabId(tab.id)}
              aria-selected={tab === shown}
              aria-controls={contentId(tab.id)}
              tabIndex={tab.id === stop ? 0 : -1}
              onFocus={(event) => {
                setFocusedTab(tab.id);
                event.currentTarget.scrollIntoView?.({ block: "nearest", inline: "nearest" });
              }}
              onKeyDown={(event) => tabKey(event, index)}
              onClick={(event) => {
                event.currentTarget.focus();
                onSelect(tab.id);
              }}
              className="workspace-panel-tab"
            >
              {tab.id === "files" ? <Folder /> : <FileText />}
              <span>{tab.label}</span>
            </button>
          ))}
        </div>
        <button
          ref={closeButton}
          type="button"
          aria-label={t.closePanel}
          className={cn(ICON_LINK, "workspace-panel-close")}
          onClick={dismiss}
        >
          <X />
        </button>
      </header>
      {tabs.map((tab) => (
        <div
          key={tab.id}
          id={contentId(tab.id)}
          role="tabpanel"
          aria-labelledby={tabId(tab.id)}
          hidden={tab !== shown}
          tabIndex={tab === shown ? 0 : undefined}
          className="min-h-0 flex-1 focus-visible:outline-hidden focus-visible:-outline-offset-2 focus-visible:ring-[3px] focus-visible:ring-inset focus-visible:ring-ring"
        >
          {tab.retain ? (
            <Activity mode={tab === shown ? "visible" : "hidden"}>{tab.content}</Activity>
          ) : tab === shown && tab.content}
        </div>
      ))}
    </dialog>
  );
}
