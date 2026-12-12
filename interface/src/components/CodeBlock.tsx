// A fenced code block of Markdown: its language, a copy button and its colours.

import type { Root, RootContent } from "hast";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useLanguage } from "../Language";
import { grammarOf } from "../model/markdown";

type Highlight = (typeof import("../model/highlight"))["highlight"];

/** Set once loaded, so that a later block is coloured on its first render. */
let loaded: Highlight | undefined;

function useColours(code: string, grammar: string | undefined): Root | undefined {
  const [highlight, setHighlight] = useState(() => loaded);
  useEffect(() => {
    if (grammar === undefined || highlight) return;
    let shown = true;
    import("../model/highlight").then(
      (module) => {
        loaded = module.highlight;
        if (shown) setHighlight(() => module.highlight);
      },
      // No network, or a newer build replaced the file: the code stays plain.
      () => {},
    );
    return () => {
      shown = false;
    };
  }, [grammar, highlight]);
  return useMemo(() => (grammar && highlight ? highlight(grammar, code) : undefined), [code, grammar, highlight]);
}

function spans(nodes: RootContent[]): ReactNode[] {
  return nodes.map((node, index) => {
    if (node.type === "text") return node.value;
    if (node.type !== "element") return null;
    const classes = node.properties["className"];
    return (
      <span key={index} className={Array.isArray(classes) ? classes.join(" ") : undefined}>
        {spans(node.children)}
      </span>
    );
  });
}

export const codeAction =
  "shrink-0 rounded-sm px-2 py-1 hover:text-foreground focus-visible:outline-hidden focus-visible:outline-offset-0 focus-visible:ring-2 focus-visible:ring-muted-foreground";

type Props = {
  code: string;
  language: string | undefined;
  action?: ReactNode;
  notice?: string;
  children?: ReactNode;
};

export function CodeBlock({ code, language, action, notice, children }: Props) {
  const { t } = useLanguage();
  const colours = useColours(code, grammarOf(language, code));
  const [copy, setCopy] = useState<keyof typeof t.copyLabel>("idle");
  useEffect(() => {
    if (copy === "idle") return;
    const timer = setTimeout(() => setCopy("idle"), 2000);
    return () => clearTimeout(timer);
  }, [copy]);

  async function write() {
    try {
      // A page served over plain HTTP, other than on this machine, has no clipboard.
      await navigator.clipboard.writeText(code);
      setCopy("copied");
    } catch {
      setCopy("failed");
    }
  }

  return (
    <figure className="markdown-code">
      <figcaption>
        <span className="min-w-0 flex-1 truncate font-mono">{language}</span>
        {action}
        <button
          type="button"
          aria-label={t.copyCode(language)}
          className={codeAction}
          onClick={() => void write()}
        >
          {t.copyLabel[copy]}
        </button>
        <span aria-live="polite" className="sr-only">
          {t.copyStatus[copy]}
        </span>
      </figcaption>
      {notice !== undefined && (
        <div role="status" aria-live="polite" className="px-3 text-xs text-muted-foreground not-empty:pt-2">
          {notice}
        </div>
      )}
      {children ?? (
        <pre>
          <code>{colours ? spans(colours.children) : code}</code>
        </pre>
      )}
    </figure>
  );
}
