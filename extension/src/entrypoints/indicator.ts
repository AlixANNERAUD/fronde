// The pill that the owner sees on a tab that Fronde opened. The background page injects this file,
// then sends the state to show. The pill is in a closed shadow root: the page cannot read it or
// click its buttons. It is a `div`, because a page could define a custom element name.
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import { browser } from "../browser.ts";
import { COLORS, type IndicatorMessage, LABELS, type Mark, pillClick, type PillMessage } from "../marks.ts";

// Inline and important: no style sheet of the page can hide or move the pill.
const HOST_STYLE =
  "all:initial!important;position:fixed!important;bottom:12px!important;z-index:2147483647!important;" +
  "display:block!important;visibility:visible!important;opacity:1!important;pointer-events:auto!important;";
const STYLE = `
  div { display: flex; align-items: center; gap: 6px; padding: 4px 4px 4px 10px; white-space: nowrap;
    user-select: none; font: 12px/1 system-ui, sans-serif; color: #fff; background: #1f2937;
    border: 1px solid #e5e7eb; border-radius: 999px; box-shadow: 0 1px 6px #0008; }
  i { width: 8px; height: 8px; border-radius: 50%; }
  button { font: inherit; color: inherit; background: #4b5563; border: 0; border-radius: 999px;
    padding: 4px 8px; cursor: pointer; }
`;

export default defineUnlistedScript(() => {
  const world = globalThis as unknown as { frondeIndicator?: boolean };
  if (world.frondeIndicator) return;
  world.frondeIndicator = true;

  let mark: Mark | null = null;
  let left = true;
  let scheduled = false;

  const host = document.createElement("div");
  host.dataset["fronde"] = "indicator";
  const root = host.attachShadow({ mode: "closed" });
  const style = document.createElement("style");
  style.textContent = STYLE;
  const pill = document.createElement("div");
  const dot = document.createElement("i");
  const label = document.createElement("span");
  label.setAttribute("role", "status");
  const toggle = document.createElement("button");
  const move = document.createElement("button");
  toggle.type = move.type = "button";
  move.textContent = "⇄";
  move.title = "Changer de coin";
  move.setAttribute("aria-label", move.title);
  pill.append(dot, label, toggle, move);
  root.append(style, pill);

  // The page can remove the pill or change its attributes. A timer keeps a page that fights back
  // from blocking the tab.
  const watcher = new MutationObserver(() => {
    if (scheduled) return;
    scheduled = true;
    setTimeout(() => {
      scheduled = false;
      attach();
    }, 100);
  });

  function attach(): void {
    watcher.disconnect();
    if (!mark) return host.remove();
    for (const { name } of [...host.attributes]) if (name !== "data-fronde") host.removeAttribute(name);
    host.style.cssText = `${HOST_STYLE}${left ? "left" : "right"}:12px!important;`;
    if (host.parentNode !== document.documentElement) document.documentElement?.append(host);
    watcher.observe(host, { attributes: true });
    watcher.observe(document, { childList: true });
    if (document.documentElement) watcher.observe(document.documentElement, { childList: true });
  }

  function render(): void {
    if (mark) {
      dot.style.background = COLORS[mark];
      label.textContent = LABELS[mark];
      toggle.textContent = mark === "paused" ? "Reprendre" : "Pause";
    }
    attach();
  }

  toggle.addEventListener("click", (event) => {
    const paused = mark ? pillClick(event, mark) : undefined;
    if (paused !== undefined) void browser.runtime.sendMessage<PillMessage>({ kind: "pill", paused });
  });
  move.addEventListener("click", (event) => {
    if (!event.isTrusted) return;
    left = !left;
    void browser.storage.local.set({ indicatorRight: !left });
    attach();
  });

  browser.runtime.onMessage.addListener((message: IndicatorMessage) => {
    if (message.kind === "indicator") {
      mark = message.mark;
      render();
    }
  });
  void browser.storage.local.get("indicatorRight").then((stored) => {
    left = !stored["indicatorRight"];
    attach();
  });
});
