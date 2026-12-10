// The code of a node's pairing page, read from the tab on which the person opened the extension.
// The browser then gives access to that one tab (`activeTab`). The node is the address of that
// tab, never an address that the page names: a page can only offer to pair with its own origin.
import { socketUrl } from "./protocol.ts";

/** The path of the node's page that shows a pairing code, after the node's address. */
const PAIRING_PATH = "/auth/browser/pair";
const CODE = /^[A-Z]{4}(-[A-Z]{4}){3}$/;

export interface PairingPage {
  url: string;
  code: string;
  secondsLeft: number;
}

/** Runs in the tab: it can use nothing from this module. */
export function readPairingPage(): PairingPage | null {
  const element = document.getElementById("fronde-pairing-code");
  if (!element) return null;
  const age = (Date.now() - performance.timeOrigin) / 1000;
  return { url: location.href, code: element.textContent ?? "", secondsLeft: Number(element.dataset["seconds"]) - age };
}

/** `URL.parse` is newer than the oldest supported Chrome. */
function parse(url: string): URL | undefined {
  try {
    return new URL(url);
  } catch {
    return undefined;
  }
}

export function isPairingAddress(url: string): boolean {
  return parse(url)?.pathname.endsWith(PAIRING_PATH) ?? false;
}

/** What to fill the pairing form with. Throws what to tell the person when the page cannot pair. */
export function offerFrom(tabUrl: string, page: PairingPage | null): { nodeUrl: string; code: string } | undefined {
  if (!page || !isPairingAddress(tabUrl)) return undefined;
  const tab = new URL(tabUrl);
  const read = parse(page.url);
  // The tab can move between the click on the icon and the read.
  if (read?.origin !== tab.origin || read.pathname !== tab.pathname) {
    throw new Error("La page a changé : rouvre l'extension.");
  }
  const nodeUrl = tab.origin + tab.pathname.slice(0, -PAIRING_PATH.length);
  // Refuses plain http outside this computer.
  socketUrl(nodeUrl);
  if (!CODE.test(page.code)) throw new Error("Le code de cette page est illisible.");
  if (!(page.secondsLeft > 0)) throw new Error("Ce code a expiré : crée-en un autre.");
  return { nodeUrl, code: page.code };
}
