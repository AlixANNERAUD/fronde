// A fenced code block of Markdown: its language, a copy button and its colours.

import type { Root, RootContent } from "hast";
import { useEffect, useMemo, useState, type ReactNode } from "react";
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

const BUTTON = { idle: "Copier", copied: "Copié", failed: "Échec" };
const ANNOUNCEMENT = { idle: "", copied: "Code copié", failed: "Impossible de copier le code" };

export function CodeBlock({ code, language }: { code: string; language: string | undefined }) {
  const colours = useColours(code, grammarOf(language, code));
  const [copy, setCopy] = useState<keyof typeof BUTTON>("idle");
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
        <span className="min-w-0 truncate font-mono">{language}</span>
        <button
          type="button"
          aria-label={language ? `Copier le code ${language}` : "Copier le code"}
          className="shrink-0 cursor-pointer rounded-sm px-2 py-1 outline-none hover:text-foreground focus-visible:ring-[3px] focus-visible:ring-ring/50"
          onClick={() => void write()}
        >
          {BUTTON[copy]}
        </button>
        <span aria-live="polite" className="sr-only">
          {ANNOUNCEMENT[copy]}
        </span>
      </figcaption>
      <pre>
        <code>{colours ? spans(colours.children) : code}</code>
      </pre>
    </figure>
  );
}
