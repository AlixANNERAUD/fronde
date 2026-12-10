// The popup: pairing, connection state, the requests that wait, the tabs of Fronde, the allowed
// sites.
import type { Pending } from "../../approvals.ts";
import { browser } from "../../browser.ts";
import { hostPattern } from "../../gate.ts";
import type { Offer } from "../../given_tabs.ts";
import { isPairingAddress, offerFrom, readPairingPage } from "../../hand_over.ts";
import { LABELS } from "../../marks.ts";
import type { PopupMessage, PopupState } from "../../popup_messages.ts";

const element = <T extends HTMLElement = HTMLElement>(id: string): T => document.getElementById(id) as T;
let shown = "";
/** The tab that the person looks at, when Fronde can take it: an `http` or `https` page. */
let front: (Offer & { title: string }) | undefined;
// The extension opens this page in a tab after the installation.
const firstRun = location.hash === "#welcome";

function send(message: PopupMessage): Promise<void> {
  return browser.runtime.sendMessage<PopupMessage, PopupState>(message).then(render);
}

function button(label: string, click: () => void, secondary = false): HTMLButtonElement {
  const result = document.createElement("button");
  result.type = "button";
  result.textContent = label;
  if (secondary) result.className = "secondary";
  result.addEventListener("click", click);
  return result;
}

async function frontTab(): Promise<typeof front> {
  // The window of the popup is the window that the person looks at.
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined || !tab.url || !/^https?:/.test(tab.url)) return undefined;
  return { tab: tab.id, origin: new URL(tab.url).origin, title: tab.title || tab.url };
}

async function refresh(): Promise<void> {
  front = await frontTab();
  await send({ kind: "state" });
}

function texts(pending: Pending): { text: string; accept: string } {
  const sites = pending.origins.join(", ");
  switch (pending.kind) {
    case "permission":
      return { text: `${pending.service} demande l'accès à ${sites}.`, accept: "Autoriser" };
    case "sign_in":
      return pending.stage === "confirm"
        ? { text: `Identifie-toi à ${pending.service} dans l'onglet Fronde, puis confirme.`, accept: "C'est fait" }
        : { text: `Connecter ${pending.service} : ouvrir ${pending.url} et t'identifier.`, accept: "Ouvrir la page" };
    case "export_cookies":
      return {
        text:
          `Copier les cookies de ${pending.service} (${sites}) vers ton nœud, pour travailler quand le navigateur ` +
          "est fermé. Un site, surtout une banque, peut refuser ces cookies depuis une autre adresse.",
        accept: "Copier",
      };
    case "tab":
      return {
        text:
          `« ${pending.from} » demande l'onglet que tu regardes : ${pending.reason}\n` +
          (front
            ? `Onglet : ${front.title} (${front.origin}). Ce site restera autorisé jusqu'à ce que tu le retires.`
            : "Va sur la page à confier, puis rouvre l'extension."),
        accept: "Confier cet onglet",
      };
    case "screenshot":
      return {
        text:
          "Autoriser les captures d'écran ? Le navigateur demande alors l'accès à tous les sites. Fronde n'agit " +
          "toujours que sur les sites autorisés, dans ses propres onglets.",
        accept: "Autoriser",
      };
  }
}

/** Gives the front tab, to answer `request` when there is one. */
function giveFront(request?: string): void {
  const offer = front;
  if (!offer) return;
  const { tab, origin } = offer;
  void browser.runtime.sendMessage<PopupMessage>(
    request === undefined
      ? { kind: "giving", offer: { tab, origin } }
      : { kind: "approving", id: request, offer: { tab, origin } },
  );
  // As in `accept`: nothing may be awaited before `permissions.request`.
  void browser.permissions.request({ origins: [hostPattern(origin)] }).then((granted) => {
    if (request !== undefined) {
      return send({ kind: "answer", id: request, accepted: granted, offer: { tab, origin } });
    }
    return send(granted ? { kind: "give", offer: { tab, origin } } : { kind: "prompt_over" });
  });
}

function accept(pending: Pending): void {
  if (pending.kind === "tab") return giveFront(pending.id);
  if (!pending.patterns.length) {
    void send({ kind: "answer", id: pending.id, accepted: true });
    return;
  }
  // `permissions.request` must run in the click itself: nothing may be awaited before it.
  void browser.runtime.sendMessage<PopupMessage>({ kind: "approving", id: pending.id });
  void browser.permissions
    .request({ origins: pending.patterns })
    .then((granted) => send({ kind: "answer", id: pending.id, accepted: granted }));
}

/** Fills the form from the node's pairing page, if the person opened the extension on it. */
async function offer(): Promise<void> {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined || !tab.url || !isPairingAddress(tab.url)) return;
  const note = element("offer");
  try {
    // The tab can move to another page or close before the script runs.
    const [read] = await browser.scripting
      .executeScript({ target: { tabId: tab.id }, func: readPairingPage })
      .catch(() => {
        throw new Error("La page a changé : rouvre l'extension.");
      });
    const found = offerFrom(tab.url, read?.result ?? null);
    if (!found) return;
    element<HTMLInputElement>("node-url").value = found.nodeUrl;
    element<HTMLInputElement>("code").value = found.code;
    note.textContent = `Code lu sur la page ouverte. Vérifie que ${found.nodeUrl} est bien ton nœud, puis appaire.`;
  } catch (error) {
    note.textContent = (error as Error).message;
  }
  note.hidden = false;
}

function render(state: PopupState): void {
  // The same state again would take the focus away from a button.
  const next = JSON.stringify([state, front]);
  if (next === shown) return;
  shown = next;
  const statuses = {
    unpaired: "Non appairé",
    connecting: "Connexion…",
    connected: `Connecté à ${state.nodeUrl}`,
    disconnected: "Déconnecté, nouvel essai en cours",
  };
  element("status").textContent = statuses[state.status];
  element("error").textContent = state.error ?? "";
  element("error").hidden = !state.error;
  element("pairing").hidden = state.paired;
  element("welcome").hidden = state.paired || !firstRun;
  element("paired").hidden = !state.paired;
  const nodeUrl = element<HTMLInputElement>("node-url");
  if (!nodeUrl.value) nodeUrl.value = state.nodeUrl;

  element("pending").replaceChildren(
    ...state.pending.map((pending) => {
      const { text, accept: label } = texts(pending);
      const item = document.createElement("li");
      const paragraph = document.createElement("p");
      paragraph.textContent = text;
      const yes = button(label, () => accept(pending));
      yes.disabled = pending.kind === "tab" && !front;
      item.append(
        paragraph,
        yes,
        button("Refuser", () => void send({ kind: "answer", id: pending.id, accepted: false }), true),
      );
      return item;
    }),
  );
  element("give").hidden = !front || state.tabs.some((tab) => tab.id === front?.tab);
  element("tabs").replaceChildren(
    ...state.tabs.map((tab) => {
      const item = document.createElement("li");
      const label = document.createElement("span");
      label.textContent = `${tab.title} : ${tab.mark ? LABELS[tab.mark] : "Inactif"}`;
      const toggle = button(
        tab.paused ? "Reprendre" : "Pause",
        () => void send({ kind: "pause", tab: tab.id, paused: !tab.paused }),
        true,
      );
      const release = button("Reprendre la main", () => void send({ kind: "release", tab: tab.id }), true);
      item.append(label, toggle, release);
      return item;
    }),
  );
  element("sites").hidden = !state.origins.length;
  element("origins").replaceChildren(
    ...state.origins.map((origin) => {
      const item = document.createElement("li");
      const label = document.createElement("span");
      label.textContent = origin;
      const remove = (): void => {
        // The host permission stays while another allowed origin uses the same host.
        const shared = state.origins.some((other) => other !== origin && hostPattern(other) === hostPattern(origin));
        if (!shared) void browser.permissions.remove({ origins: [hostPattern(origin)] });
        void send({ kind: "forget_origin", origin });
      };
      item.append(label, button("Retirer", remove, true));
      return item;
    }),
  );
}

element("pairing").addEventListener("submit", (event) => {
  event.preventDefault();
  element("status").textContent = "Appairage…";
  shown = "";
  void send({
    kind: "pair",
    nodeUrl: element<HTMLInputElement>("node-url").value,
    code: element<HTMLInputElement>("code").value,
  });
});
element("unpair").addEventListener("click", () => void send({ kind: "unpair" }));
element("give").addEventListener("click", () => giveFront());

void browser.runtime.sendMessage<PopupMessage>({ kind: "prompt_over" });
void frontTab().then(async (tab) => {
  front = tab;
  const state = await browser.runtime.sendMessage<PopupMessage, PopupState>({ kind: "state" });
  render(state);
  // A paired extension never takes the code of a page: the person unpairs first.
  if (!state.paired) await offer();
});
setInterval(() => void refresh(), 1000);
