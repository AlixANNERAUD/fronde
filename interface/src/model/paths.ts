// The paths that an agent's text names in its working folder. Such text can carry injected
// content: a path that leads outside the folder is no path at all. The node checks again.

/** `src/main.rs:42` and `src/main.rs:42:7` name the file. */
export const withoutLine = (path: string): string => path.replace(/(:\d+){1,2}$/, "");

/** The path that a Markdown link or image names, without its fragment and its encoding. */
export function hrefPath(href: string): string | undefined {
  const path = href.split(/[?#]/, 1)[0] ?? "";
  try {
    return withoutLine(decodeURIComponent(path));
  } catch {
    return undefined;
  }
}

/** Whether inline code could be a file's path: asking the node about every word would not help. */
export const looksLikeFile = (code: string): boolean =>
  code.includes("/") || /\.[A-Za-z0-9]{1,10}$/.test(code);

/**
 * The path below the working folder `root` of what `candidate` names, read from the folder's
 * directory `base`; `undefined` when it leads outside or is not a path.
 */
export function workPath(candidate: string, root: string | undefined, base = ""): string | undefined {
  if (!candidate || candidate.length > 4096 || /[\n\0]|:\/\//.test(candidate) || candidate.endsWith("/")) {
    return undefined;
  }
  let path = candidate;
  let from = base;
  if (candidate.startsWith("/")) {
    if (!root || !candidate.startsWith(`${root}/`)) return undefined;
    path = candidate.slice(root.length + 1);
    from = "";
  }
  const parts: string[] = [];
  for (const part of `${from}/${path}`.split("/")) {
    if (part === "..") {
      if (parts.pop() === undefined) return undefined;
    } else if (part !== "" && part !== ".") {
      parts.push(part);
    }
  }
  return parts.length > 0 ? parts.join("/") : undefined;
}

/** The directory of a path below the working folder; empty for the folder itself. */
export const parentOf = (path: string): string => path.slice(0, Math.max(0, path.lastIndexOf("/")));

export const nameOf = (path: string): string => path.slice(path.lastIndexOf("/") + 1);
