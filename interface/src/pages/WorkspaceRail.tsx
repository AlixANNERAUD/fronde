import { useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import { PlaceLink } from "../components/PlaceLink";
import { useLanguage } from "../Language";

export const RAIL_ID = "workspace-thread-rail";

const WIDTH = "fronde.rail.width";
const EXPANDED = "fronde.rail.expanded";
const DEFAULT_WIDTH = 256;
const MIN_WIDTH = 208;
const CENTER_WIDTH = 640;

function preference(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function remember(key: string, value: string | null) {
  try {
    if (value === null) localStorage.removeItem(key);
    else localStorage.setItem(key, value);
  } catch {
    // The browser may refuse storage; the current window still keeps its controls.
  }
}

export function useRailVisibility() {
  const [expanded, setExpanded] = useState(() => preference(EXPANDED) !== "false");
  return [expanded, (next: boolean) => {
    setExpanded(next);
    remember(EXPANDED, String(next));
  }] as const;
}

export function RailGlyph() {
  return (
    <svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8">
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <path d="M9 5v14" />
    </svg>
  );
}

export function WorkspaceBrand() {
  const { t } = useLanguage();
  return <PlaceLink place={{ view: "list" }} aria-label="Conversations" title={t.allThreads} className="workspace-brand">
    <img src="/icon.svg" width={16} height={16} alt="" />
    Fronde
  </PlaceLink>;
}

function subscribeToWidth(update: () => void) {
  const observer = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(update);
  observer?.observe(document.documentElement);
  window.addEventListener("resize", update);
  return () => {
    observer?.disconnect();
    window.removeEventListener("resize", update);
  };
}

function viewport() {
  const rootFont = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
  return String(window.innerWidth) + ":" + String(rootFont);
}

function initialWidth() {
  const value = Number(preference(WIDTH));
  return Number.isFinite(value) && value >= MIN_WIDTH ? value : DEFAULT_WIDTH;
}

export function WorkspaceRail({ children, actions, collapse }: {
  children: ReactNode;
  actions: ReactNode;
  collapse: () => void;
}) {
  const { language } = useLanguage();
  const label = language === "fr" ? "Largeur des conversations" : "Conversation sidebar width";
  const [preferred, setPreferred] = useState(initialWidth);
  const [dragWidth, setDragWidth] = useState<number>();
  const drag = useRef<{ pointer: number; x: number; width: number; moved: boolean } | null>(null);
  const [windowWidth = window.innerWidth, font = 16] = useSyncExternalStore(subscribeToWidth, viewport).split(":").map(Number);
  const minimum = Math.max(MIN_WIDTH, Math.ceil(13 * font));
  const maximum = Math.max(minimum, windowWidth - CENTER_WIDTH);
  const limit = (width: number) => Math.round(Math.min(maximum, Math.max(minimum, width)));
  const width = limit(dragWidth ?? preferred);
  const setWidth = (requested: number) => {
    const next = limit(requested);
    if (next === width) return;
    setPreferred(next);
    remember(WIDTH, String(next));
  };
  const cancelDrag = () => {
    drag.current = null;
    setDragWidth(undefined);
  };
  return (
    <aside id={RAIL_ID} className="workspace-sidebar workspace-rail" style={{ "--workspace-rail-width": width + "px" } as CSSProperties}>
      <div className="workspace-rail-head">
        <WorkspaceBrand />
      </div>
      {children}
      <div className="workspace-rail-footer">{actions}</div>
      <div
        role="separator"
        aria-orientation="vertical"
        aria-label={label}
        aria-controls={RAIL_ID}
        aria-keyshortcuts="ArrowLeft ArrowRight Home End"
        aria-valuemin={minimum}
        aria-valuemax={maximum}
        aria-valuenow={width}
        aria-valuetext={width + " px"}
        tabIndex={0}
        className="workspace-rail-resize"
        onDoubleClick={() => {
          cancelDrag();
          setPreferred(DEFAULT_WIDTH);
          remember(WIDTH, null);
        }}
        onKeyDown={(event) => {
          if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
          const next = { ArrowLeft: width - 32, ArrowRight: width + 32, Home: minimum, End: maximum }[event.key];
          if (next === undefined) return;
          event.preventDefault();
          setWidth(next);
        }}
        onPointerDown={(event) => {
          if (event.button !== 0 || drag.current) return;
          event.preventDefault();
          event.currentTarget.focus({ preventScroll: true });
          event.currentTarget.setPointerCapture(event.pointerId);
          drag.current = { pointer: event.pointerId, x: event.clientX, width, moved: false };
        }}
        onPointerMove={(event) => {
          const start = drag.current;
          if (!start || start.pointer !== event.pointerId) return;
          const delta = event.clientX - start.x;
          if (!start.moved && Math.abs(delta) < 4) return;
          start.moved = true;
          setDragWidth(limit(start.width + delta));
        }}
        onPointerUp={(event) => {
          const start = drag.current;
          if (!start || start.pointer !== event.pointerId) return;
          const proposed = start.width + event.clientX - start.x;
          cancelDrag();
          if (!start.moved) return;
          if (proposed < minimum / 4) collapse();
          else {
            const next = limit(proposed);
            if (next !== start.width) {
              setPreferred(next);
              remember(WIDTH, String(next));
            }
          }
        }}
        onPointerCancel={cancelDrag}
        onLostPointerCapture={cancelDrag}
      />
    </aside>
  );
}
