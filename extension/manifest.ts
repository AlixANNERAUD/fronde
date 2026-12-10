/** The manifest of one browser family. `chromium` covers Chrome and Edge, `firefox` covers Zen. */
export function manifest(family: "chromium" | "firefox", version: string): Record<string, unknown> {
  const icons = { 48: "icons/icon-48.png", 128: "icons/icon-128.png" };
  const common = {
    manifest_version: 3,
    name: "Fronde",
    version,
    description: "Lets your own Fronde node use the sites that you allow, from your browser.",
    icons,
    action: { default_title: "Fronde", default_popup: "popup.html", default_icon: icons },
    permissions: [
      // The one tab on which the person opens the extension: it reads the pairing code there.
      "activeTab",
      "alarms",
      "cookies",
      // Not "WithHostAccess": the extension also blocks redirects to hosts that it cannot access.
      "declarativeNetRequest",
      "downloads",
      "notifications",
      "scripting",
      "storage",
      "tabGroups",
      "webNavigation",
      "webRequest",
    ],
    // Nothing is granted at installation. The extension asks for one origin when it needs it.
    optional_host_permissions: ["<all_urls>"],
    // Without this, Firefox upgrades ws:// to wss://, which breaks a node on loopback.
    content_security_policy: { extension_pages: "script-src 'self'; object-src 'self';" },
  };
  if (family === "chromium") {
    return {
      ...common,
      // The first version whose service worker stays alive while a WebSocket is active.
      minimum_chrome_version: "116",
      background: { service_worker: "background.js" },
    };
  }
  return {
    ...common,
    // In sight after the installation, not in the extensions menu: pairing needs a click on it.
    action: { ...common.action, default_area: "navbar" },
    background: { scripts: ["background.js"] },
    browser_specific_settings: {
      gecko: {
        id: "browser-extension@fronde",
        // Tab groups need 139 and the data collection declaration needs 140, the oldest supported
        // release. MAIN-world scripts need only 128.
        strict_min_version: "140.0",
        data_collection_permissions: {
          required: ["authenticationInfo", "websiteActivity", "websiteContent"],
        },
      },
    },
  };
}
