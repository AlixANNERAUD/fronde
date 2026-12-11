// The panel on the right of the conversation, with a tab for each kind of viewer: over the whole
// screen on a narrow one. A new viewer is one more entry in `tabs`. This browser remembers the
// width that the reader gave it.

import {
  useId, useLayoutEffect, useRef, useState, useSyncExternalStore,
  type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode,
} from "react";
import { X } from "./icons";
import { ICON_LINK } from "./PlaceLink";
import { cn } from "./primitives";

// Viewers must not take focus on mount or after a request: the reader may already be typing.
export type Tab = { id: string; label: string; content: ReactNode };

type Props = {
  tabs: Tab[];
  active: string;
  onSelect: (id: string) => void;
  onClose: () => void;
};

const WIDTH = "fronde.panel.width";
const NARROWEST = 320;
const STEP = 32;
// Keep this at Tailwind's lg breakpoint; above it the panel sits beside the chat.
const NARROW = "(width < 64rem)";

function subscribeToViewport(update: () => void): () => void {
  const media = matchMedia(NARROW);
  media.addEventListener("change", update);
  return () => media.removeEventListener("change", update);
}

const narrowScreen = () => matchMedia(NARROW).matches;

function storedWidth(): number | undefined {
  try {
    const width = Number(localStorage.getItem(WIDTH));
    return width >= NARROWEST ? width : undefined;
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

export function SidePanel({ tabs, active, onSelect, onClose }: Props) {
  const [width, setWidth] = useState(storedWidth);
  const [focusedTab, setFocusedTab] = useState<string>();
  const panel = useRef<HTMLDialogElement>(null);
  const closeButton = useRef<HTMLButtonElement>(null);
  const opener = useRef<HTMLElement>(null);
  const modality = useRef<boolean>(undefined);
  const id = useId();
  const narrow = useSyncExternalStore(subscribeToViewport, narrowScreen);
  useLayoutEffect(() => {
    const dialog = panel.current;
    if (!dialog || modality.current === narrow) return;
    const before = document.activeElement;
    const wasInside = dialog.contains(before);
    if (!wasInside && before instanceof HTMLElement) opener.current = before;
    if (dialog.open) dialog.close();
    if (narrow) dialog.showModal();
    else dialog.show();
    modality.current = narrow;
    if (wasInside && before instanceof HTMLElement) before.focus();
    if (!wasInside || document.activeElement !== before) {
      (dialog.querySelector<HTMLButtonElement>('[role="tab"][aria-selected="true"]') ?? closeButton.current)?.focus();
    }
  }, [narrow]);
  const dismiss = () => {
    const restore = panel.current?.contains(document.activeElement);
    panel.current?.close();
    onClose();
    if (restore && opener.current?.isConnected) opener.current.focus();
  };
  const clamp = (wanted: number) => Math.round(Math.max(NARROWEST, Math.min(wanted, innerWidth * 0.8)));
  const resize = (wanted: number) => {
    const next = clamp(wanted);
    setWidth(next);
    store(next);
  };
  const drag = (event: PointerEvent<HTMLDivElement>) => {
    if (!panel.current || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    // The panel ends at the window's right edge: its left edge follows the pointer.
    resize(panel.current.getBoundingClientRect().right - event.clientX);
  };
  const resizeKey = (event: KeyboardEvent) => {
    const towards = { ArrowLeft: STEP, ArrowRight: -STEP }[event.key];
    if (towards === undefined) return;
    event.preventDefault();
    resize((width ?? panel.current?.getBoundingClientRect().width ?? NARROWEST) + towards);
  };
  const shown = tabs.find((tab) => tab.id === active) ?? tabs[0];
  const stop = tabs.some((tab) => tab.id === focusedTab) ? focusedTab : shown?.id;
  const tabId = (tab: string) => `${id}-tab-${tab}`;
  const contentId = (tab: string) => `${id}-content-${tab}`;
  const tabKey = (event: KeyboardEvent, index: number) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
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
      aria-label="Panneau latéral"
      aria-modal={narrow || undefined}
      onCancel={(event) => {
        event.preventDefault();
        dismiss();
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape" && !event.defaultPrevented && !event.nativeEvent.isComposing) {
          event.preventDefault();
          dismiss();
        }
      }}
      style={width === undefined ? undefined : ({ "--panel-width": `${width}px` } as CSSProperties)}
      // The widest it may be leaves room for the list and the conversation.
      className="fixed inset-0 z-20 m-0 flex h-dvh max-h-none w-dvw min-w-0 max-w-none flex-col bg-background text-foreground not-open:hidden pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] lg:relative lg:inset-auto lg:z-auto lg:w-(--panel-width,40%) lg:max-w-[calc(100%-36rem)] lg:min-w-80 lg:shrink-0 lg:border-l"
    >
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label="Largeur du panneau"
        aria-valuenow={width}
        tabIndex={0}
        onPointerDown={(event) => {
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
        }}
        onPointerMove={drag}
        onKeyDown={resizeKey}
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize touch-none outline-none hover:bg-ring/40 focus-visible:bg-ring/60 max-lg:hidden"
      />
      <header className="flex h-12 shrink-0 items-center gap-1 border-b px-2">
        <div
          role="tablist"
          aria-label="Vues du panneau"
          className="flex min-w-0 flex-1 gap-1 overflow-x-auto p-1"
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) setFocusedTab(undefined);
          }}
        >
          {tabs.map((tab, index) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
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
              className={cn(
                "min-h-11 max-w-full shrink-0 cursor-pointer truncate rounded-sm px-3 text-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-8",
                tab === shown ? "font-semibold" : "text-muted-foreground",
              )}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <button ref={closeButton} type="button" aria-label="Fermer le panneau" className={ICON_LINK} onClick={dismiss}>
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
          className="min-h-0 flex-1 outline-none focus-visible:ring-[3px] focus-visible:ring-inset focus-visible:ring-ring"
        >
          {tab === shown && tab.content}
        </div>
      ))}
    </dialog>
  );
}
