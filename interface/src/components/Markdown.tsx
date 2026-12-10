// Markdown that an agent wrote: chat messages and reports. Raw HTML is dropped.

import type { Element, ElementContent } from "hast";
import { createContext, memo, useContext } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { imageHost, linkTarget } from "../model/markdown";
import { CodeBlock } from "./CodeBlock";
import { cn } from "./primitives";

const OUTSIDE = { target: "_blank", rel: "noopener noreferrer" };

/** An image in a link must not make a link of its own. */
const InLink = createContext(false);

function textOf(node: ElementContent | undefined): string {
  if (!node) return "";
  if (node.type === "text") return node.value;
  return node.type === "element" ? node.children.map(textOf).join("") : "";
}

function Fence({ node }: { node?: Element }) {
  const code = node?.children[0];
  const classes = code?.type === "element" ? code.properties["className"] : undefined;
  const language = Array.isArray(classes)
    ? classes.map(String).find((name) => name.startsWith("language-"))
    : undefined;
  return <CodeBlock code={textOf(code).replace(/\n$/, "")} language={language?.slice("language-".length)} />;
}

/**
 * A chat image is a link, never an `<img>`: loading it would send whatever its address carries
 * to its server, with no one having asked.
 */
function ImageLink({ src, alt }: { src?: string | Blob; alt?: string }) {
  const inLink = useContext(InLink);
  const address = typeof src === "string" ? src : undefined;
  const host = imageHost(address);
  if (host === undefined) return alt;
  const label = `Image : ${alt || "sans description"}`;
  if (inLink) return label;
  return (
    <>
      <a href={address} title={address} {...OUTSIDE}>
        <bdi>{label}</bdi>
      </a>
      <span className="markdown-destination"> ({host})</span>
    </>
  );
}

// One object for the life of the page: a new one would remount every block at each chunk.
const SHARED: Components = {
  a: ({ node, href, children }) => {
    const target = linkTarget(href, textOf(node));
    if (!target) return children;
    return (
      <>
        <a href={href} title={href} {...OUTSIDE}>
          {/* Isolated, so that direction marks in the text cannot rewrite what follows. */}
          <bdi>
            <InLink value>{children}</InLink>
          </bdi>
        </a>
        {target.destination !== undefined && (
          <span className="markdown-destination"> ({target.destination})</span>
        )}
      </>
    );
  },
  pre: Fence,
  table: ({ children }) => (
    <div className="markdown-table">
      <table>{children}</table>
    </div>
  ),
};

const CHAT: Components = { ...SHARED, img: ImageLink };

const REPORT: Components = {
  ...SHARED,
  img: ({ src, alt, title }) =>
    typeof src === "string" && src.startsWith("https://") ? (
      <img src={src} alt={alt} title={title} loading="lazy" referrerPolicy="no-referrer" />
    ) : (
      <span>{alt}</span>
    ),
};

const PLUGINS = [remarkGfm];

/** Memoized: only the message that is arriving is parsed again. */
export const Markdown = memo(function Markdown({ text, report = false }: { text: string; report?: boolean }) {
  return (
    <div className={cn("markdown wrap-break-word", !report && "markdown-chat")}>
      <ReactMarkdown skipHtml remarkPlugins={PLUGINS} components={report ? REPORT : CHAT}>
        {text}
      </ReactMarkdown>
    </div>
  );
});
