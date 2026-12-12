import { useEffect, useState } from "react";
import { useLanguage } from "../Language";
import { canDraw, draw, type Picture } from "../model/diagram";
import { CodeBlock, codeAction } from "./CodeBlock";

/** Mounted for exactly one fence. Do not start a renderer for every draft or replayed message. */
export function Diagram({ code }: { code: string }) {
  const { t } = useLanguage();
  const [open, setOpen] = useState(false);
  const [picture, setPicture] = useState<Picture>();
  const [failed, setFailed] = useState(false);
  const [large, setLarge] = useState(false);

  useEffect(() => {
    if (!open) return;
    const dark = window.matchMedia("(prefers-color-scheme: dark)");
    let current: AbortController;
    function update() {
      current?.abort();
      current = new AbortController();
      const { signal } = current;
      draw(code, dark.matches, signal).then(
        (image) => {
          if (!signal.aborted) setPicture(image);
        },
        () => {
          if (signal.aborted) return;
          unavailable();
        },
      );
    }
    update();
    dark.addEventListener("change", update);
    return () => {
      current.abort();
      dark.removeEventListener("change", update);
    };
  }, [code, open]);

  function unavailable() {
    setFailed(true);
    setPicture(undefined);
    setOpen(false);
  }

  function toggle() {
    setPicture(undefined);
    setFailed(false);
    setLarge(false);
    setOpen(!open);
  }

  const label = open ? (picture ? t.showSource : t.cancel) : failed ? t.diagramRetry : t.showDiagram;
  const action = canDraw(code) ? (
    <button type="button" className={codeAction} aria-label={label} onClick={toggle}>
      {open ? (picture ? t.diagramSource : t.cancel) : failed ? t.diagramRetry : t.diagram}
    </button>
  ) : (
    <span title={t.diagramHint}>{t.diagramOnlySource}</span>
  );
  const notice = failed ? t.diagramFailed : open && !picture ? t.loading : "";
  const zoom = large ? t.fitDiagram : t.enlargeDiagram;
  return (
    <CodeBlock code={code} language="mermaid" action={action} notice={notice}>
      {open && picture ? (
        <div className="max-h-[70dvh] overflow-auto p-2" tabIndex={0} role="region" aria-label={t.diagram}>
          <button
            type="button"
            aria-label={zoom}
            title={zoom}
            className={`mx-auto block rounded-sm focus-visible:outline-hidden focus-visible:outline-offset-0 focus-visible:ring-2 focus-visible:ring-muted-foreground ${large ? "w-max cursor-zoom-out" : "max-w-full cursor-zoom-in"}`}
            onClick={() => setLarge(!large)}
          >
            <img
              src={picture.src}
              alt={t.diagram}
              width={large ? undefined : picture.width}
              className={large ? "max-w-none" : "max-w-full"}
              onError={unavailable}
            />
          </button>
        </div>
      ) : undefined}
    </CodeBlock>
  );
}
