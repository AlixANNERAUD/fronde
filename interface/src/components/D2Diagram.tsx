import { useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { useLanguage } from "../Language";
import { d2FanOut, type FanOut } from "../model/d2";
import { CodeBlock, codeAction } from "./CodeBlock";

function Branches({ root, leaves }: FanOut) {
  const { t } = useLanguage();
  const [current, setCurrent] = useState(0);

  function move(event: KeyboardEvent<HTMLDivElement>, index: number) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.nativeEvent.isComposing) return;
    const next = {
      ArrowUp: index - 1,
      ArrowDown: index + 1,
      Home: 0,
      End: leaves.length - 1,
    }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    const item = event.currentTarget.parentElement?.children[next];
    if (item instanceof HTMLElement) item.focus();
  }

  return (
    <div className="px-2 pt-1 pb-2 text-sm leading-snug wrap-anywhere sm:p-3">
      <div className="w-fit rounded-md bg-primary px-2 py-0.5 font-medium text-primary-foreground sm:px-3 sm:py-1.5 forced-colors:outline">{root}</div>
      <div role="list" aria-label={t.d2Destinations(root)} className="ms-3 sm:ms-4">
        {leaves.map((leaf, index) => (
          <div
            key={leaf}
            role="listitem"
            aria-keyshortcuts="ArrowDown ArrowUp Home End"
            tabIndex={index === current ? 0 : -1}
            onFocus={() => setCurrent(index)}
            onKeyDown={(event) => move(event, index)}
            className="d2-branch relative w-fit scroll-mb-1 ps-5 pt-2"
          >
            <span className="block rounded-md border bg-secondary px-2 py-0.5 text-secondary-foreground sm:px-3 sm:py-1.5">{leaf}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function D2Diagram({ code }: { code: string }) {
  const { t } = useLanguage();
  const [open, setOpen] = useState(false);
  const pressed = useRef<HTMLButtonElement | null>(null);
  // Keep the toggle and opening branch in sight in the bottom-aligned chat.
  useLayoutEffect(() => {
    const button = pressed.current;
    pressed.current = null;
    if (button && document.activeElement === button) {
      button.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    }
  }, [open]);

  const graph = d2FanOut(code);
  if (!graph) return <CodeBlock code={code} language="d2" notice={t.diagramOnlySource} />;
  const action = (
    <button
      type="button"
      className={`${codeAction} aria-expanded:scroll-mb-16`}
      aria-label={open ? t.showSource : t.d2Preview}
      aria-expanded={open}
      onClick={(event) => {
        pressed.current = event.currentTarget;
        setOpen(!open);
      }}
    >
      {open ? t.diagramSource : t.preview}
    </button>
  );
  return (
    <CodeBlock code={code} language="d2" action={action}>
      {open ? <Branches {...graph} /> : undefined}
    </CodeBlock>
  );
}
