// Page driving in the extension's isolated world. The background page injects this file, then calls
// `frondePage` with one command.
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import type { PageCommand, PageOutcome } from "../page_command.ts";

const MAX_SNAPSHOT_CHARACTERS = 200_000;

const world = globalThis as unknown as {
  frondePage?: (command: PageCommand) => PageOutcome;
  frondeReferences?: Map<string, Element>;
  frondeSecretFields?: WeakSet<Element>;
};

function secretFields(): WeakSet<Element> {
  return (world.frondeSecretFields ??= new WeakSet<Element>());
}

const INTERACTIVE = "a[href],button,input,select,textarea,summary,[contenteditable=''],[contenteditable=true],[onclick]," +
  "[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch]," +
  "[role=combobox],[role=textbox]";
const CONTAINERS: Record<string, string> = {
  nav: "navigation",
  main: "main",
  form: "form",
  table: "table",
  tr: "row",
  ul: "list",
  ol: "list",
  li: "listitem",
  dialog: "dialog",
};
const SKIPPED = new Set(["script", "style", "noscript", "template", "head"]);

function visible(element: Element): boolean {
  const style = getComputedStyle(element);
  if (style.display === "none" || style.visibility === "hidden") return false;
  if (style.display === "contents") return true;
  const box = element.getBoundingClientRect();
  return box.width > 0 || box.height > 0 || element.children.length > 0;
}

/** `…` shows a cut. It also lets the background hide the start of a secret left there. */
function cut(text: string): string {
  return text.length > 200 ? `${text.slice(0, 200)}…` : text;
}

function clean(text: string | null | undefined): string {
  return cut((text ?? "").replace(/\s+/g, " ").trim());
}

function role(element: Element): string {
  const explicit = element.getAttribute("role");
  if (explicit) return explicit;
  const tag = element.tagName.toLowerCase();
  if (tag === "a") return "link";
  if (tag === "button" || tag === "summary") return "button";
  if (tag === "select") return "combobox";
  if (tag === "textarea") return "textbox";
  if (tag === "input") {
    const type = (element as HTMLInputElement).type;
    if (["button", "submit", "reset", "image"].includes(type)) return "button";
    if (type === "checkbox" || type === "radio") return type;
    return "textbox";
  }
  return "clickable";
}

function name(element: Element): string {
  const labelled = element.getAttribute("aria-labelledby");
  const input = element as HTMLInputElement;
  const named =
    element.getAttribute("aria-label") ??
    labelled?.split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ") ??
    input.labels?.[0]?.textContent ??
    (element.tagName === "INPUT" && ["button", "submit", "reset"].includes(input.type) ? input.value : null) ??
    (element.tagName === "INPUT" || element.tagName === "SELECT" || element.tagName === "TEXTAREA"
      ? null
      : (element as HTMLElement).innerText);
  return clean(named || element.getAttribute("alt") || element.getAttribute("title") ||
    element.getAttribute("placeholder") || element.getAttribute("name"));
}

function state(element: Element): string {
  const input = element as HTMLInputElement;
  const parts: string[] = [];
  if (element.tagName === "A") parts.push(`href=${JSON.stringify(cut((element as HTMLAnchorElement).href))}`);
  if (element.tagName === "INPUT") {
    parts.push(`type=${input.type}`);
    if (input.type === "checkbox" || input.type === "radio") parts.push(input.checked ? "checked" : "unchecked");
    // A password or secret-typed field never exposes its value in a snapshot.
    else if (input.value) {
      parts.push(
        input.type === "password" || secretFields().has(element)
          ? 'value="***"'
          : `value=${JSON.stringify(clean(input.value))}`,
      );
    }
  }
  if (element.tagName === "SELECT") {
    const select = element as HTMLSelectElement;
    parts.push(`value=${JSON.stringify(clean(select.selectedOptions[0]?.text))}`);
    parts.push(`options=${JSON.stringify([...select.options].slice(0, 50).map((option) => clean(option.text)))}`);
  }
  if (element.tagName === "TEXTAREA" && input.value) {
    parts.push(secretFields().has(element) ? 'value="***"' : `value=${JSON.stringify(clean(input.value))}`);
  }
  if (input.disabled) parts.push("disabled");
  return parts.length ? ` ${parts.join(" ")}` : "";
}

function accessibility(): string {
  const references = (world.frondeReferences = new Map<string, Element>());
  const lines: string[] = [];
  let size = 0;
  const add = (depth: number, line: string): void => {
    lines.push(`${"  ".repeat(depth)}${line}`);
    size += line.length;
  };
  const walk = (node: Node, depth: number): void => {
    if (size > MAX_SNAPSHOT_CHARACTERS) return;
    if (node.nodeType === Node.TEXT_NODE) {
      const text = clean(node.textContent);
      if (text) add(depth, `text ${JSON.stringify(text)}`);
      return;
    }
    if (!(node instanceof Element)) return;
    const tag = node.tagName.toLowerCase();
    if (SKIPPED.has(tag) || node.getAttribute("aria-hidden") === "true" || !visible(node)) return;
    if (node.matches(INTERACTIVE)) {
      const reference = `e${references.size + 1}`;
      references.set(reference, node);
      add(depth, `[${reference}] ${role(node)} ${JSON.stringify(name(node))}${state(node)}`);
      return;
    }
    const heading = /^h([1-6])$/.exec(tag);
    if (heading) add(depth, `heading(${heading[1]}) ${JSON.stringify(clean((node as HTMLElement).innerText))}`);
    if (tag === "img" && node.getAttribute("alt")) add(depth, `image ${JSON.stringify(clean(node.getAttribute("alt")))}`);
    const container = CONTAINERS[tag];
    if (container) add(depth, container);
    const inner = container ? depth + 1 : depth;
    if (!heading) {
      for (const child of node.shadowRoot?.childNodes ?? []) walk(child, inner);
      for (const child of node.childNodes) walk(child, inner);
    } else {
      // A heading may hold a link.
      for (const child of node.querySelectorAll(INTERACTIVE)) walk(child, depth + 1);
    }
  };
  walk(document.body ?? document.documentElement, 0);
  return lines.join("\n");
}

function find(command: { ref?: string; selector?: string }): Element | PageOutcome {
  let element: Element | null | undefined;
  if (command.ref) {
    element = world.frondeReferences?.get(command.ref);
    if (!element?.isConnected) {
      return { ok: false, code: "no_such_element", message: `No element ${command.ref}: take a new snapshot.` };
    }
    return element;
  }
  if (!command.selector) return { ok: false, code: "invalid_request", message: 'Send "ref" or "selector".' };
  try {
    element = document.querySelector(command.selector);
  } catch {
    return { ok: false, code: "invalid_request", message: `"${command.selector}" is not a CSS selector.` };
  }
  return element ?? {
    ok: false,
    code: "no_such_element",
    message: `Nothing matches "${command.selector}": take a snapshot to see the page.`,
  };
}

/** Only a password input: a screenshot shows what any other field holds. */
function isSecretTarget(element: Element): boolean {
  return element instanceof HTMLInputElement && element.type === "password";
}

const NOT_A_PASSWORD: PageOutcome = {
  ok: false,
  code: "invalid_request",
  message:
    'A secret can only be typed into a password input (<input type="password">): screenshots show what other ' +
    "fields hold. Take a snapshot and pick the field with type=password.",
};

function type(element: Element, text: string, submit: boolean, secret = false): PageOutcome {
  if (secret && !isSecretTarget(element)) return NOT_A_PASSWORD;
  element.scrollIntoView({ block: "center" });
  const target = element as HTMLInputElement;
  target.focus();
  // The page can show the password as text when the field takes the focus.
  if (secret && !isSecretTarget(element)) return NOT_A_PASSWORD;
  if (element instanceof HTMLSelectElement) {
    const option = [...element.options].find((o) => o.value === text || clean(o.text) === clean(text));
    if (!option) return { ok: false, code: "no_such_element", message: `The list has no option "${text}".` };
    element.value = option.value;
  } else if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
    // Frameworks watch the property of the instance: the prototype's setter makes them see the change.
    const prototype = element instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    Object.getOwnPropertyDescriptor(prototype, "value")!.set!.call(element, text);
  } else if ((element as HTMLElement).isContentEditable) {
    element.textContent = text;
  } else {
    return { ok: false, code: "invalid_request", message: "This element takes no text: pick an input." };
  }
  if (secret) secretFields().add(element);
  else secretFields().delete(element);
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  if (submit) {
    if (target.form) target.form.requestSubmit();
    else {
      for (const kind of ["keydown", "keypress", "keyup"]) {
        element.dispatchEvent(new KeyboardEvent(kind, { key: "Enter", code: "Enter", bubbles: true }));
      }
    }
  }
  return { ok: true, value: {} };
}

export default defineUnlistedScript(() => {
  world.frondePage = (command: PageCommand): PageOutcome => {
    if (command.action === "snapshot") {
      const content = command.mode === "text" ? (document.body?.innerText ?? "") : accessibility();
      return {
        ok: true,
        value: {
          url: location.href,
          title: document.title,
          content: content.slice(0, MAX_SNAPSHOT_CHARACTERS),
          truncated: content.length > MAX_SNAPSHOT_CHARACTERS,
        },
      };
    }
    if (command.action === "wait") {
      if (command.selector) {
        const element = find(command);
        if (element instanceof Element) return { ok: true, value: { found: visible(element) } };
        return element.ok === false && element.code === "invalid_request" ? element : { ok: true, value: { found: false } };
      }
      return { ok: true, value: { found: (document.body?.innerText ?? "").includes(command.text ?? "") } };
    }
    const element = find(command);
    if (!(element instanceof Element)) return element;
    if (command.action === "link") {
      const link = element.closest<HTMLAnchorElement>("a[download]");
      return { ok: true, value: { href: link?.href ?? "" } };
    }
    if (command.action === "type") {
      return type(element, command.text ?? "", command.submit === true, command.secret === true);
    }
    element.scrollIntoView({ block: "center" });
    if (command.action === "click") {
      (element as HTMLElement).click();
      return { ok: true, value: {} };
    }
    return { ok: false, code: "unsupported", message: "Unknown page action." };
  };
});
