// Math in an agent's Markdown, with KaTeX. This module is loaded only for a text that may hold
// some (`mayHaveMath`), so that the page's main bundle does not carry KaTeX.

import "katex/dist/katex.min.css";
import type { Parents, Root } from "mdast";
import type { Construct, Extension, State } from "micromark-util-types";
import type { Options } from "react-markdown";
import rehypeKatex from "rehype-katex";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import type { Processor } from "unified";

/** A longer formula shows as source: KaTeX runs on the page's thread. */
const LONGEST_FORMULA = 5000;

const WORD = /[\p{L}\p{N}]/u;
const character = (code: number | null) => (code !== null && code > 0 ? String.fromCodePoint(code) : "");

/**
 * remark-math reads `$5 and $10` as a formula. A single dollar opens or closes one only as Pandoc
 * has it, with no space inside it, and here with no letter or digit against it outside. Refused
 * while it is parsed, the dollar stays text and what follows it (a code span, another formula)
 * still reads as itself.
 */
function strictDollar(construct: Construct): Construct {
  return {
    ...construct,
    tokenize(effects, ok, nok) {
      const before = character(this.previous);
      const start = this.now();
      const closed: State = (code) => {
        const source = this.sliceSerialize({ start, end: this.now() });
        const strict =
          source.startsWith("$$") ||
          (!/^\$\s|\s\$$/.test(source) && !WORD.test(before) && !WORD.test(character(code)));
        return strict ? ok(code) : nok(code);
      };
      return construct.tokenize.call(this, effects, closed, nok);
    },
  };
}

function settle(parent: Parents, source: string): void {
  const written = (node: Parents["children"][number]) =>
    source.slice(node.position?.start.offset ?? 0, node.position?.end.offset ?? 0);
  parent.children.forEach((node, index) => {
    if (node.type === "math") {
      // A block whose closing `$$` has not arrived runs to the end of the text.
      const closed = /\n[ \t>]*\$\$+[ \t]*$/.test(written(node));
      if (!closed || node.value.length > LONGEST_FORMULA) {
        parent.children[index] = { type: "code", lang: "latex", value: written(node) };
      }
    } else if (node.type === "inlineMath" && node.value.length > LONGEST_FORMULA) {
      parent.children[index] = { type: "inlineCode", value: written(node) };
    } else if (node.type === "paragraph") {
      // `$$…$$` alone on its line is a displayed formula, as agents mean it.
      const [only, ...others] = node.children;
      if (only?.type === "inlineMath" && others.length === 0 && written(only).startsWith("$$")) {
        only.data = { ...only.data, hProperties: { className: ["language-math", "math-display"] } };
      }
    }
    const child = parent.children[index];
    if (child && "children" in child) settle(child, source);
  });
}

function strictMath(this: Processor) {
  remarkMath.call(this);
  const added = (this.data() as { micromarkExtensions?: Extension[] }).micromarkExtensions?.at(-1);
  const dollar = added?.text?.[36];
  if (added && dollar && !Array.isArray(dollar)) added.text = { ...added.text, 36: strictDollar(dollar) };
  return (tree: unknown, file: { value: unknown }) => settle(tree as Root, String(file.value));
}

export const remarkPlugins: NonNullable<Options["remarkPlugins"]> = [remarkGfm, strictMath];

// The formula is text an agent wrote: no link, no HTML, no outside file (`trust`), and bounded
// sizes and macro expansions. A formula KaTeX cannot read shows as its source: rehype-katex
// catches the error and renders again with `throwOnError` off.
export const rehypePlugins: NonNullable<Options["rehypePlugins"]> = [
  [rehypeKatex, { trust: false, strict: "ignore", maxSize: 50, maxExpand: 500, errorColor: "var(--destructive)" }],
];
