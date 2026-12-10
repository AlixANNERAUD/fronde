// What the chat and the file viewer accept from Markdown that an agent wrote. Such text can carry
// injected content, so a link or an image says where it leads.

/** The address, if the page may link to it: absolute, and http, https or mailto. */
function allowed(href: string | undefined): URL | undefined {
  if (!href) return undefined;
  let url: URL;
  try {
    url = new URL(href);
  } catch {
    return undefined;
  }
  return ["http:", "https:", "mailto:"].includes(url.protocol) ? url : undefined;
}

/** The host of an image's address, if the page may link to it. */
export function imageHost(src: string | undefined): string | undefined {
  const url = allowed(src);
  return url && url.protocol !== "mailto:" ? url.host : undefined;
}

/**
 * `undefined`: show the link's text only. Else `destination` is what to write after the text,
 * `undefined` when the text is the address itself.
 */
export function linkTarget(href: string | undefined, text: string): { destination: string | undefined } | undefined {
  const url = allowed(href);
  if (!url || href === undefined) return undefined;
  // The text of an address the writer typed as it is. A user name before the host
  // (`https://bank.example@evil.example`) reads as another host, so it does not count.
  const bare =
    url.username === "" &&
    url.password === "" &&
    (href === text ||
      (text.startsWith("www.") && href === `http://${text}`) ||
      (/^[^\s:/@]+@[^\s:/@]+$/.test(text) && href === `mailto:${text}`));
  if (bare) return { destination: undefined };
  return { destination: url.protocol === "mailto:" ? url.pathname || href : url.host };
}

// The names a code fence may give to the grammars that `highlight.ts` loads. A `Map`, so that a
// fence named `constructor` finds nothing.
const GRAMMARS = new Map<string, string>(
  Object.entries({
    rust: "rust",
    rs: "rust",
    typescript: "typescript",
    ts: "typescript",
    tsx: "typescript",
    javascript: "javascript",
    js: "javascript",
    jsx: "javascript",
    mjs: "javascript",
    cjs: "javascript",
    python: "python",
    py: "python",
    bash: "bash",
    sh: "bash",
    shell: "bash",
    zsh: "bash",
    console: "shell",
    shellsession: "shell",
    json: "json",
    jsonc: "json",
    toml: "ini",
    ini: "ini",
    yaml: "yaml",
    yml: "yaml",
    html: "xml",
    xml: "xml",
    svg: "xml",
    css: "css",
    diff: "diff",
    patch: "diff",
    sql: "sql",
    markdown: "markdown",
    md: "markdown",
  }),
);

/** Highlighting runs on the page's thread, again for each chunk of a message that arrives. */
const LONGEST_HIGHLIGHTED = 50_000;

/** The grammar that colours this code, `undefined` to show it plain. */
export function grammarOf(language: string | undefined, code: string): string | undefined {
  if (language === undefined || code.length > LONGEST_HIGHLIGHTED) return undefined;
  return GRAMMARS.get(language.toLowerCase());
}

// `$…$` by the rules of `math.ts`, `$$`, or a `math` fence.
const MATH = /\$\$|\$(?!\s)(?:\\[\s\S]|[^$\\])+?(?<!\s)\$(?![\p{L}\p{N}])|(```|~~~)[ \t]*math\b/u;

/** Whether the text may hold math, which is what loads KaTeX. */
export function mayHaveMath(text: string): boolean {
  return MATH.test(text);
}
