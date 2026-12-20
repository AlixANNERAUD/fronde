// Experimental desktop Chrome Web Speech subset. The default engine may be remote.
// Checking for a writable expando is not enough: require the actual Web IDL accessors.
import type { Language } from "./language";

type Options = { langs: string[]; processLocally: true; quality: "dictation" };
type Recognition = {
  processLocally: boolean;
  quality: string;
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  start(): void;
  stop(): void;
  abort(): void;
  onstart: () => void;
  onaudiostart: () => void;
  onaudioend: () => void;
  onresult: (event: { results: ArrayLike<{ isFinal: boolean; 0?: { transcript: string } }> }) => void;
  onerror: (event: { error: string }) => void;
  onend: () => void;
};

type Engine = {
  new (): Recognition;
  available(options: Options): Promise<string>;
  install(options: Options): Promise<boolean>;
};

type Hints = { mobile: boolean; platform: string; brands: { brand: string; version: string }[] };

function desktopEngine(): Engine | undefined {
  try {
    if (window.isSecureContext !== true || location.protocol !== "https:" || window.top !== window) return;
    if (typeof navigator.userActivation?.isActive !== "boolean") return;
    const hints = (navigator as Navigator & { userAgentData?: Hints }).userAgentData;
    if (hints?.mobile !== false || !["macOS", "Windows", "Linux"].includes(hints.platform) ||
        !hints.brands.some(({ brand, version }) => brand === "Google Chrome" && Number(version) >= 150)) return;
    const engine = (window as Window & { SpeechRecognition?: Engine }).SpeechRecognition;
    if (typeof engine !== "function" || typeof engine.available !== "function" || typeof engine.install !== "function") return;
    const proto = engine.prototype;
    if (![proto.start, proto.stop, proto.abort].every((method) => typeof method === "function")) return;
    for (const key of ["processLocally", "quality"]) {
      const field = Object.getOwnPropertyDescriptor(proto, key);
      if (!field?.get || !field.set) return;
    }
    return engine;
  } catch {
    return;
  }
}

export type DictationState = "setup" | "enabling" | "enabled" | "ready" | "opening" | "listening" | "finishing"
  | "denied" | "silent" | "timeout" | "unavailable";

/** One editor and one language. Only a separate Start gesture can reach recognition. */
export function localDictation(language: Language, show: (state?: DictationState) => void) {
  const Engine = desktopEngine();
  if (!Engine) return;
  const lang = language === "fr" ? "fr-FR" : "en-US";
  const options: Options = { langs: [lang], processLocally: true, quality: "dictation" };
  let idle: "ready" | "setup" | undefined;
  let revision = 0;
  let active: Recognition | undefined;
  let limit: ReturnType<typeof setTimeout>;
  let finishing = false;

  const gesture = () => navigator.userActivation?.isActive === true && document.visibilityState === "visible"
    && desktopEngine() === Engine;

  const check = async (enable = false) => {
    if (enable && (idle !== "setup" || !gesture())) return;
    const attempt = ++revision;
    if (enable) show("enabling");
    try {
      if (enable && await Engine.install(options) !== true) throw new Error();
      if (attempt !== revision) return;
      const status = await Engine.available(options);
      if (attempt !== revision) return;
      if (status === "available") idle = "ready";
      else if (!enable && (status === "downloadable" || status === "downloading")) idle = "setup";
      else throw new Error();
      show(enable ? "enabled" : idle);
    } catch {
      if (enable && attempt === revision) show("unavailable");
    }
  };

  function abort(engine: Recognition) {
    try { engine.abort(); } catch { /* The browser may already have torn the session down. */ }
  }

  function dispose() {
    ++revision;
    if (!active) return;
    const old = active;
    active = undefined;
    clearTimeout(limit);
    abort(old);
  }

  function cancel(next: DictationState | undefined = idle) {
    // A background availability query cannot start the microphone.
    if (!idle) return;
    dispose();
    show(next);
  }

  function cancelPhrase() {
    if (active) cancel();
  }

  const start = (insert: (text: string) => void) => {
    if (idle !== "ready" || active || !gesture()) return;
    try {
      const engine = new Engine();
      if (Object.getPrototypeOf(engine) !== Engine.prototype ||
          Object.hasOwn(engine, "processLocally") || Object.hasOwn(engine, "quality") ||
          engine.processLocally !== false || engine.quality !== "command") throw new Error();
      engine.lang = lang;
      engine.continuous = false;
      engine.interimResults = false;
      engine.quality = "dictation";
      engine.processLocally = true;
      if (engine.processLocally !== true || engine.quality !== "dictation" || engine.lang !== lang) throw new Error();
      active = engine;
      finishing = false;
      let text = "";
      // A cancellation during a pending browser permission check can precede a late start.
      engine.onstart = engine.onaudiostart = () => {
        if (active !== engine) abort(engine);
        else if (!finishing) show("listening");
      };
      engine.onaudioend = () => {
        if (active !== engine) return;
        finishing = true;
        show("finishing");
      };
      engine.onresult = ({ results }) => {
        // Non-continuous recognition returns at most one final utterance.
        if (active === engine && results[0]?.isFinal) text = results[0][0]?.transcript.trim() ?? "";
      };
      engine.onerror = ({ error }) => {
        if (active !== engine) return;
        cancel(error === "not-allowed" ? "denied" : error === "no-speech" ? "silent" : "unavailable");
      };
      engine.onend = () => {
        if (active !== engine) return;
        active = undefined;
        clearTimeout(limit);
        show(text ? "ready" : "silent");
        if (text && document.visibilityState === "visible") insert(text);
      };
      show("opening");
      limit = setTimeout(() => cancel("timeout"), 60_000);
      engine.start();
    } catch (error) {
      cancel(error instanceof DOMException && error.name === "NotAllowedError" ? "denied" : "unavailable");
    }
  };

  function stop() {
    if (!active || finishing) return;
    finishing = true;
    show("finishing");
    try { active.stop(); } catch { cancel("unavailable"); }
  }

  return { check, start, stop, cancel, cancelPhrase, dispose };
}
