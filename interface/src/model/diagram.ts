// Input limits contain layout work, not trust. Even an accepted diagram runs only in an
// opaque origin with no network. Do not import Mermaid itself on the authenticated page.
import bootstrap from "./diagram-frame.js?raw";

export function canDraw(code: string): boolean {
  if (code.length > 4096 || code.split(/[;\n]/).length > 80) return false;
  if (!/^\s*(?:(?:flowchart|graph)[ \t]+(?:TD|TB|LR|RL|BT)|sequenceDiagram)(?=\s|;|$)/.test(code)) return false;
  // No config, rich labels, shapes with images, fan-out, links or user styles. Keep the
  // original source intact instead of trying to edit its meaning into a supported diagram.
  if (/[<&`#\\]|%%\s*\{|@\s*\{|:::|\/\/|\$\$|\burl\s*\(/i.test(code)) return false;
  if (/(?:^|[;\n])\s*(?:click|links?|style|classDef|class|linkStyle|properties|details)\b/i.test(code)) return false;
  return (code.match(/[-=]{2,}|-\.|->>?|-[x)]/gi)?.length ?? 0) <= 64;
}

export type Picture = { src: string; width: number };

const PNG = "data:image/png;base64,";
const MAX_LENGTH = 4 * 1024 * 1024;

/** The image crosses the boundary, never the renderer's SVG, HTML or event bindings. */
function picture(value: unknown): Picture | undefined {
  if (typeof value !== "string" || value.length > MAX_LENGTH || !value.startsWith(PNG + "iVBORw0KGgoAAAANSUhEUg")) {
    return undefined;
  }
  try {
    const bytes = Uint8Array.from(atob(value.slice(PNG.length, PNG.length + 32)), (c) => c.charCodeAt(0));
    const header = new DataView(bytes.buffer);
    const width = header.getUint32(16);
    const height = header.getUint32(20);
    if (!width || !height || width > 4096 || height > 4096 || width * height > 4_000_000) return undefined;
    return { src: value, width: Math.ceil(width / 2) };
  } catch {
    return undefined;
  }
}

export function draw(code: string, dark: boolean, signal: AbortSignal): Promise<Picture> {
  return new Promise((resolve, reject) => {
    if (!canDraw(code) || signal.aborted) return reject();
    const frame = document.createElement("iframe");
    const { port1, port2 } = new MessageChannel();
    const timer = setTimeout(fail, 10_000);
    let stopped = false;
    function stop() {
      stopped = true;
      clearTimeout(timer);
      signal.removeEventListener("abort", fail);
      port1.close();
      port2.close();
      frame.remove();
    }
    function fail() {
      stop();
      reject();
    }

    signal.addEventListener("abort", fail);
    port1.onmessageerror = fail;
    port1.onmessage = ({ data }) => {
      stop();
      const image = picture(data);
      if (image) resolve(image);
      else reject();
    };

    frame.setAttribute("sandbox", "allow-scripts");
    frame.setAttribute("aria-hidden", "true");
    frame.tabIndex = -1;
    frame.className = "pointer-events-none invisible fixed top-0 left-0";
    frame.width = "1024";
    frame.referrerPolicy = "no-referrer";
    // A one-use port belongs only to this frame. Its origin is opaque, so postMessage
    // needs "*"; neither another frame nor a global message can supply the result.
    frame.addEventListener("load", () => {
      if (!stopped) frame.contentWindow?.postMessage({ code, dark }, "*", [port2]);
    }, { once: true });

    import("@mermaid-js/tiny/dist/mermaid.tiny.js?raw").then(({ default: engine }) => {
      if (stopped) return;
      const nonce = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16))));
      const policy = `default-src 'none'; script-src 'nonce-${nonce}'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'`;
      // Only local, versioned scripts belong here. The source arrives as plain data after load.
      frame.srcdoc = `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${policy}">
        <body><script nonce="${nonce}">${engine}</script><script nonce="${nonce}">${bootstrap}</script>`;
      document.body.append(frame);
    }).catch(fail);
  });
}
