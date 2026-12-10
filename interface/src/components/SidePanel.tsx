// The panel on the right of the conversation, with a tab for each kind of viewer: over the whole
// screen on a narrow one. A new viewer is one more entry in `tabs`. This browser remembers the
// width that the reader gave it.

import { useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { X } from "./icons";
import { ICON_LINK } from "./PlaceLink";
import { cn } from "./primitives";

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
  const panel = useRef<HTMLElement>(null);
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
  const key = (event: KeyboardEvent) => {
    const towards = { ArrowLeft: STEP, ArrowRight: -STEP }[event.key];
    if (towards === undefined) return;
    event.preventDefault();
    resize((width ?? panel.current?.getBoundingClientRect().width ?? NARROWEST) + towards);
  };
  const shown = tabs.find((tab) => tab.id === active) ?? tabs[0];
  return (
    <aside
      ref={panel}
      aria-label="Panneau latéral"
      style={width === undefined ? undefined : ({ "--panel-width": `${width}px` } as CSSProperties)}
      // The widest it may be leaves room for the list and the conversation.
      className="fixed inset-0 z-20 flex min-w-0 flex-col bg-background pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] lg:relative lg:z-auto lg:h-dvh lg:w-(--panel-width,40%) lg:max-w-[calc(100%-36rem)] lg:min-w-80 lg:shrink-0 lg:border-l"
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
        onKeyDown={key}
        className="absolute inset-y-0 -left-1 z-10 w-2 cursor-col-resize touch-none outline-none hover:bg-ring/40 focus-visible:bg-ring/60 max-lg:hidden"
      />
      <header className="flex h-12 shrink-0 items-center gap-1 border-b px-2">
        <div role="tablist" className="flex min-w-0 flex-1 gap-1 overflow-x-auto">
          {tabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="tab"
              id={`panel-tab-${tab.id}`}
              aria-selected={tab === shown}
              aria-controls="panel-content"
              onClick={() => onSelect(tab.id)}
              className={cn(
                "min-h-11 shrink-0 cursor-pointer rounded-sm px-3 text-sm outline-none hover:bg-accent focus-visible:ring-[3px] focus-visible:ring-ring/50 md:min-h-8",
                tab === shown ? "font-semibold" : "text-muted-foreground",
              )}
            >
              {tab.label}
            </button>
          ))}
        </div>
        <button type="button" aria-label="Fermer le panneau" className={ICON_LINK} onClick={onClose}>
          <X />
        </button>
      </header>
      <div id="panel-content" role="tabpanel" aria-labelledby={`panel-tab-${shown?.id}`} className="min-h-0 flex-1">
        {shown?.content}
      </div>
    </aside>
  );
}
