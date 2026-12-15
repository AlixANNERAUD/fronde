// Markdown that an agent wrote: chat messages and the files of its working folder. Raw HTML is
// dropped.

import type { Element, ElementContent } from "hast";
import { createContext, memo, useContext, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { fileUrl, type Folder } from "../model/folder";
import { imageHost, linkTarget, mayHaveMath } from "../model/markdown";
import { hrefPath, looksLikeFile, withoutLine, workPath } from "../model/paths";
import { CodeBlock } from "./CodeBlock";
import { D2Diagram } from "./D2Diagram";
import { Diagram } from "./Diagram";
import { FilesContext } from "./FilesContext";
import { cn } from "./primitives";

const OUTSIDE = { target: "_blank", rel: "noopener noreferrer" };

/** An image or inline code in a link must not make a link of its own. */
const InLink = createContext(false);

/** The directory that relative paths start from, in the working folder. */
const Base = createContext("");

const noSubscription = () => () => {};

/** The file of the working folder that `candidate` names, once the node says it exists. */
function useFile(candidate: string | undefined): { path: string; open: () => void } | undefined {
  const files = useContext(FilesContext);
  const base = useContext(Base);
  const version = useSyncExternalStore(
    files?.folder.subscribe ?? noSubscription,
    () => files?.folder.version ?? 0,
  );
  const [found, setFound] = useState<{ folder: Folder; candidate: string; path: string }>();
  useEffect(() => {
    if (!files || candidate === undefined) return;
    let current = true;
    void files.folder.find(candidate, base, () => current).then((path) => {
      if (current) setFound(path === undefined ? undefined : { folder: files.folder, candidate, path });
    });
    return () => {
      current = false;
    };
  }, [files, candidate, base, version]);
  if (!files || found?.folder !== files.folder || found.candidate !== candidate) return undefined;
  return { path: found.path, open: () => files.open(found.path) };
}

function FileButton({ file, children }: { file: { path: string; open: () => void }; children: ReactNode }) {
  return (
    <button type="button" className="markdown-file" title={file.path} onClick={(event) => {
      event.currentTarget.focus();
      file.open();
    }}>
      <InLink value>{children}</InLink>
    </button>
  );
}

/** A link that is no web address: the file it names, else its text only. */
function PathLink({ href, children }: { href: string | undefined; children: ReactNode }) {
  const file = useFile(href ? hrefPath(href) : undefined);
  return file ? <FileButton file={file}>{children}</FileButton> : children;
}

/** Inline code that is exactly a file's path opens it. */
function InlineCode({ text, children }: { text: string; children: ReactNode }) {
  const inLink = useContext(InLink);
  const path = withoutLine(text);
  const file = useFile(!inLink && looksLikeFile(path) ? path : undefined);
  const code = <code>{children}</code>;
  return file ? <FileButton file={file}>{code}</FileButton> : code;
}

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
  const source = textOf(code).replace(/\n$/, "");
  // A new chunk inside a diagram invalidates the requested preview, not just its image.
  if (language?.toLowerCase() === "language-d2") return <D2Diagram key={source} code={source} />;
  if (language?.toLowerCase() === "language-mermaid") return <Diagram key={source} code={source} />;
  return <CodeBlock code={source} language={language?.slice("language-".length)} />;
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
    if (!target) return <PathLink href={href}>{children}</PathLink>;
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
  // A fenced block is `pre`'s: it reads the node, and never shows this element.
  code: ({ node, children, className }) =>
    className ? <code className={className}>{children}</code> : <InlineCode text={textOf(node)}>{children}</InlineCode>,
  pre: Fence,
  table: ({ children }) => (
    <div className="markdown-table">
      <table>{children}</table>
    </div>
  ),
};

const CHAT: Components = { ...SHARED, img: ImageLink };

/** An image of the working folder loads through the node; any other is a link, as in the chat. */
function LocalImage({ src, alt }: { src?: string | Blob; alt?: string }) {
  const files = useContext(FilesContext);
  const base = useContext(Base);
  const address = typeof src === "string" ? src : undefined;
  if (!files || address === undefined || imageHost(address) !== undefined) {
    return <ImageLink src={address} alt={alt} />;
  }
  const named = hrefPath(address);
  const path = named === undefined ? undefined : workPath(named, files.folder.root, base);
  return path === undefined ? alt : <img src={fileUrl(files.folder.thread, path)} alt={alt} loading="lazy" />;
}

const FILE: Components = { ...SHARED, img: LocalImage };

const PLUGINS = [remarkGfm];

type Math = typeof import("../model/math");

/** Set once loaded, so that a later formula is drawn on its first render. */
let math: Math | undefined;

/** The math plugins for a text that needs them, once they arrived. */
function useMath(needed: boolean): Math | undefined {
  const [loaded, setLoaded] = useState(() => math);
  useEffect(() => {
    if (!needed || loaded) return;
    let shown = true;
    import("../model/math").then(
      (module) => {
        math = module;
        if (shown) setLoaded(module);
      },
      // No network, or a newer build replaced the file: the formulas stay as written.
      () => {},
    );
    return () => {
      shown = false;
    };
  }, [needed, loaded]);
  return needed ? loaded : undefined;
}

/**
 * `base` is set for a file of the working folder: the directory its relative paths start from.
 * Memoized: only the message that is arriving is parsed again.
 */
export const Markdown = memo(function Markdown({ text, base }: { text: string; base?: string }) {
  const file = base !== undefined;
  const plugins = useMath(mayHaveMath(text));
  return (
    <div className={cn("markdown wrap-break-word", !file && "markdown-chat")}>
      <Base value={base ?? ""}>
        <ReactMarkdown
          skipHtml
          remarkPlugins={plugins?.remarkPlugins ?? PLUGINS}
          rehypePlugins={plugins?.rehypePlugins}
          components={file ? FILE : CHAT}
        >
          {text}
        </ReactMarkdown>
      </Base>
    </div>
  );
});
