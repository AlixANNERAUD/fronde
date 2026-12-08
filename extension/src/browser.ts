// Firefox has `browser.*`; Chrome and Edge have `chrome.*`, which returns promises in Manifest V3.
// The shapes that Fronde uses are the same, so one name covers both.
export const browser: typeof chrome =
  (globalThis as { browser?: typeof chrome }).browser ?? globalThis.chrome;

/** True in Firefox and its forks, Zen among them. */
export function isFirefox(): boolean {
  return "getBrowserInfo" in browser.runtime;
}
