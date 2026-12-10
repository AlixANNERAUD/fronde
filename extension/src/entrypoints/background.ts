// The background script: a service worker in Chrome and Edge, an event page in Firefox. It wires the
// parts to the browser. `main` registers the listeners synchronously, so that events wake it. WXT also
// imports this module in Node at build time: everything that uses the browser is in `main`.
import { defineBackground } from "wxt/utils/define-background";
import { Approvals, type Pending } from "../approvals.ts";
import { browser, isFirefox } from "../browser.ts";
import { Connection, type Socket } from "../connection.ts";
import { exportCookies } from "../cookies.ts";
import { clearRules, forceHeaders } from "../force_headers.ts";
import { Gate, hostPattern } from "../gate.ts";
import { giveTab, type Offer } from "../given_tabs.ts";
import type { PillMessage } from "../marks.ts";
import type { PopupMessage, PopupState } from "../popup_messages.ts";
import { Vault } from "../placeholders.ts";
import { runPage } from "../pages.ts";
import { type Credentials, type Device, RequestError } from "../protocol.ts";
import { inject, listen, pageReport } from "../recorder.ts";
import { RecordStore } from "../records.ts";
import { enforceOrigins, watchRedirects } from "../redirects.ts";
import { handleRequest, type RequestDependencies } from "../requests.ts";
import type { RunnerDependencies } from "../runner.ts";
import { BADGE_COLOR, Signals } from "../signals.ts";
import { Tabs } from "../tabs.ts";
import { TypedSecrets } from "../typed_secrets.ts";

const DEFAULT_NODE_URL = "http://127.0.0.1:8484";

export default defineBackground(() => {
  const gate = new Gate({
    load: async () => ((await browser.storage.local.get("origins"))["origins"] as string[] | undefined) ?? [],
    save: (origins) => browser.storage.local.set({ origins }),
    contains: (pattern) => browser.permissions.contains({ origins: [pattern] }),
    enforce: enforceOrigins,
  });

  const vault = new Vault((secrets) => void browser.storage.session.set({ secrets }));
  // In memory only, as the vault: a background page that was stopped must not forget them.
  const typed = new TypedSecrets((typedSecrets) => void browser.storage.session.set({ typedSecrets }));
  const records = new RecordStore(vault, typed);
  const tabs = new Tabs();
  const ready = Promise.all([
    tabs.ready,
    clearRules(),
    gate.sync(),
    browser.storage.session.get("secrets").then((s) => vault.load((s["secrets"] as [string, string][]) ?? [])),
    browser.storage.session.get("typedSecrets").then((s) => typed.load((s["typedSecrets"] as string[]) ?? [])),
  ]);

  const approvals = new Approvals((added) => {
    void browser.action.setBadgeText({ text: approvals.list().length ? String(approvals.list().length) : "" });
    void signals.showAll();
    if (added) notify(added);
  });

  const signals = new Signals({ tabs, gate, pending: () => approvals.list().length });
  tabs.changed = (id) => void ready.then(() => signals.show(id));

  function setPaused(id: number, paused: boolean): void {
    const tab = tabs.pause(id, paused);
    // A page that loaded during the pause has no recorder yet.
    if (!paused && tab && tabs.recorded(id) && gate.holds(tab.url)) inject(id);
  }

  function notify(pending: Pending): void {
    const messages: Record<Pending["kind"], string> = {
      permission: `${pending.service} demande l'accès à ${pending.origins[0]}.`,
      sign_in: pending.stage === "confirm" ? "" : `Connecter ${pending.service}.`,
      export_cookies: `Copier les cookies de ${pending.service} vers ton nœud ?`,
      screenshot: "Fronde demande à faire des captures d'écran.",
      tab: `« ${pending.from} » demande l'onglet que tu regardes.`,
    };
    const message = messages[pending.kind];
    if (!message) return;
    void browser.notifications.create(`fronde-${pending.id}`, {
      type: "basic",
      iconUrl: browser.runtime.getURL("icons/icon-128.png"),
      title: "Fronde",
      message: `${message} Ouvre l'extension Fronde pour répondre.`,
    });
  }

  const runner: RunnerDependencies = {
    fetch: (input, init) => fetch(input, init),
    gate,
    vault,
    forceHeaders,
    watchRedirects,
  };

  const requestDependencies: RequestDependencies = {
    gate,
    approvals,
    runner,
    records,
    exportCookies,
    page: (request) =>
      runPage(request, {
        tabs,
        gate,
        runner,
        redactSecret: (secret) => typed.add(secret),
        allowScreenshots: async ({ id }) => {
          const allowed = await approvals.ask({
            id,
            kind: "screenshot",
            service: "",
            origins: [],
            patterns: ["<all_urls>"],
          });
          if (allowed !== true) {
            throw new RequestError("declined", "The person refused screenshots. Read the page with a snapshot.");
          }
        },
      }),
    openSignIn: (url) => tabs.open(url, { focus: true, recorded: false }),
    signedIn: async (id) => {
      const tab = await tabs.get(id, true);
      tabs.record(id);
      if (gate.holds(tab.url)) inject(id);
      return { tab: id, url: tab.url };
    },
    handedTab: async (id) => {
      const tab = await tabs.get(id);
      return { tab: id, url: tab.url, title: tab.title ?? "" };
    },
    refusePaused: (id) => tabs.refusePaused(id),
  };

  async function device(): Promise<Device> {
    const { os } = await browser.runtime.getPlatformInfo();
    const kind = isFirefox() ? "firefox" : navigator.userAgent.includes("Edg/") ? "edge" : "chrome";
    const label = { firefox: "Firefox", edge: "Edge", chrome: "Chrome" }[kind];
    return { name: `${label} (${os})`, browser: kind, extension_version: browser.runtime.getManifest().version };
  }

  async function stored(): Promise<{ nodeUrl: string; credentials?: Credentials }> {
    const { nodeUrl = DEFAULT_NODE_URL, credentials } = (await browser.storage.local.get(["nodeUrl", "credentials"])) as {
      nodeUrl?: string;
      credentials?: Credentials;
    };
    return credentials ? { nodeUrl, credentials } : { nodeUrl };
  }

  /** Removes the device token and every permission that the person gave to the node. */
  async function forget(): Promise<void> {
    const patterns = (await gate.approved()).map(hostPattern);
    const screenshots = await browser.permissions.contains({ origins: ["<all_urls>"] });
    const origins = screenshots ? [...patterns, "<all_urls>"] : patterns;
    if (origins.length) await browser.permissions.remove({ origins }).catch(() => undefined);
    await gate.clear();
    // This removes the pill and the badge of each tab too.
    for (const id of tabs.ids()) tabs.release(id);
    vault.clear();
    records.clear();
    await browser.storage.local.remove("credentials");
  }

  const connection = new Connection({
    socket: (url) => new WebSocket(url) as unknown as Socket,
    load: stored,
    save: (nodeUrl, credentials) => browser.storage.local.set({ nodeUrl, credentials }),
    forget,
    device,
    handle: async (request, signals) => {
      await ready;
      return handleRequest(request, requestDependencies, signals);
    },
    redact: (value) => typed.result(value),
    cancel: (id) => approvals.answer(id, "cancelled"),
    dropped: () => approvals.clear(),
    alive: () => void browser.runtime.getPlatformInfo(),
  });

  const granted = (patterns: string[]): Promise<boolean> => browser.permissions.contains({ origins: patterns });
  const give = (offer: Offer): Promise<boolean> => giveTab(offer, { gate, tabs, granted, inject });

  /** Takes the person's acceptance only when the browser gave the permissions. */
  async function accept(id: string, offer?: Offer): Promise<void> {
    const pending = approvals.get(id);
    if (!pending) return;
    // A request for a tab stays when the tab left the site: the person can try again.
    if (pending.kind === "tab") {
      if (offer && (await give(offer))) {
        pending.tab = offer.tab;
        approvals.answer(id, true);
      }
      return;
    }
    const held = !pending.patterns.length || (await granted(pending.patterns));
    if (held) for (const origin of pending.origins) await gate.approve(origin);
    approvals.answer(id, held);
  }

  const permissionsChanged = (): void => void gate.sync().then(() => signals.showAll());
  browser.permissions.onAdded.addListener(permissionsChanged);
  browser.permissions.onRemoved.addListener(permissionsChanged);

  // The popup may close when the browser shows its permission prompt, before it can answer.
  const approving = new Map<string, { patterns: string[]; run(): unknown }>();
  /** The key of a tab that the person gives without a request. A request has a number. */
  const GIVING = "give";
  browser.permissions.onAdded.addListener(() => {
    for (const [key, { patterns, run }] of approving) {
      void granted(patterns).then((held) => {
        if (held && approving.delete(key)) void run();
      });
    }
  });

  async function state(): Promise<PopupState> {
    await ready;
    const { nodeUrl, credentials } = await stored();
    const result: PopupState = {
      nodeUrl,
      paired: credentials !== undefined,
      status: connection.status,
      pending: approvals.list(),
      origins: await gate.approved(),
      tabs: (await tabs.overview()).map(({ id, url, title, paused }) => {
        const mark = tabs.mark(id, (address) => gate.holds(address));
        const entry = { id, title: title || url, paused: paused === true };
        return mark ? { ...entry, mark } : entry;
      }),
    };
    if (connection.error) result.error = connection.error;
    return result;
  }

  async function popup(message: PopupMessage): Promise<PopupState> {
    switch (message.kind) {
      case "pair":
        // The error shows in the state.
        await connection.pair(message.nodeUrl, message.code).catch((error: Error) => (connection.error = error.message));
        break;
      case "unpair":
        await connection.unpair();
        break;
      case "prompt_over":
        // A later grant, for another reason, must not finish what the person refused.
        approving.clear();
        break;
      case "approving": {
        const { id, offer } = message;
        const patterns = offer ? [hostPattern(offer.origin)] : approvals.get(id)?.patterns;
        if (patterns) approving.set(id, { patterns, run: () => accept(id, offer) });
        break;
      }
      case "giving": {
        const { offer } = message;
        approving.set(GIVING, { patterns: [hostPattern(offer.origin)], run: () => give(offer) });
        break;
      }
      case "answer":
        approving.delete(message.id);
        if (message.accepted) await accept(message.id, message.offer);
        else approvals.answer(message.id, false);
        break;
      case "give":
        approving.delete(GIVING);
        await give(message.offer);
        break;
      case "release":
        // What was recorded goes too: the person takes the tab back.
        if (tabs.release(message.tab)) records.forget(message.tab);
        break;
      case "forget_origin":
        await gate.forget(message.origin);
        await signals.showAll();
        break;
      case "pause":
        setPaused(message.tab, message.paused);
        break;
      case "state":
        void connection.start();
        break;
    }
    return state();
  }

  type Message = PopupMessage | PillMessage | { kind: "record"; report: unknown };
  browser.runtime.onMessage.addListener((message: Message, sender, respond) => {
    // The pill of an owned tab. A page cannot send messages, and the pill takes only trusted clicks.
    if (message.kind === "pill") {
      const tab = sender.tab?.id;
      if (tab !== undefined && sender.frameId === 0) void ready.then(() => setPaused(tab, message.paused === true));
      return false;
    }
    if (message.kind === "record") {
      const tab = sender.tab?.id;
      const report = pageReport(message.report);
      const url = sender.url;
      if (report && tab !== undefined && url) {
        void ready.then(() => {
          // The page may have lost its approval since the script went in.
          if (tabs.recorded(tab) && gate.holds(url)) records.report(tab, report, new URL(url).origin);
        });
      }
      return false;
    }
    // Only the extension's own pages give orders; a content script runs inside a web page.
    if (!sender.url?.startsWith(browser.runtime.getURL(""))) return false;
    void popup(message).then(respond);
    return true;
  });

  // The first run leads the person to pairing.
  browser.runtime.onInstalled.addListener(({ reason }) => {
    if (reason === "install") void browser.tabs.create({ url: browser.runtime.getURL("popup.html#welcome") });
  });

  void browser.action.setBadgeBackgroundColor({ color: BADGE_COLOR });
  // A stopped background page lost what its tabs showed.
  void ready.then(() => signals.showAll());

  tabs.listen();
  listen(records, { tab: (id) => tabs.recorded(id), url: (url) => gate.holds(url) }, ready);

  // An alarm wakes a stopped background page, which then reconnects.
  browser.alarms.onAlarm.addListener(() => void connection.start());
  browser.runtime.onStartup.addListener(() => void connection.start());
  void browser.alarms.create("reconnect", { periodInMinutes: 0.5 });
  void connection.start();
});
