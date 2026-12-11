import { cleanup } from "@testing-library/react";
import { afterEach } from "vitest";

// Testing Library only cleans up by itself with Vitest's globals.
afterEach(cleanup);

// Make the interface fixtures independent of the test runner's locale.
Object.defineProperty(navigator, "languages", { configurable: true, get: () => ["fr-FR"] });

// jsdom does not implement these platform APIs; the browser smoke test covers real modality.
if (typeof window.matchMedia !== "function") {
  window.matchMedia = (media) => Object.assign(new EventTarget(), { media, matches: false }) as MediaQueryList;
}
if (typeof HTMLDialogElement.prototype.show !== "function") {
  HTMLDialogElement.prototype.show = function () { this.open = true; };
  HTMLDialogElement.prototype.showModal = HTMLDialogElement.prototype.show;
  HTMLDialogElement.prototype.close = function () { this.open = false; };
}
