// The WXT build of the extension. `chromium` covers Chrome and Edge, `firefox` covers Zen.
// `npm run build` writes dist/chromium and dist/firefox. WXT cleans only these two directories:
// dist/signed stays, because Mozilla signs a version only once. Each script is self-contained:
// the injected scripts and Firefox's event page cannot import modules.
import { fileURLToPath } from "node:url";
import { defineConfig } from "wxt";

const root = fileURLToPath(new URL(".", import.meta.url));
const icons = { 48: "icons/icon-48.png", 128: "icons/icon-128.png" };

export default defineConfig({
  srcDir: "src",
  outDir: "dist",
  outDirTemplate: "{{browser}}",
  // WXT builds Manifest V2 for Firefox by default.
  manifestVersion: 3,
  imports: false,
  // WXT takes the version from package.json, and the popup and the background from src/entrypoints.
  manifest: ({ browser }) => {
    const common = {
      name: "Fronde",
      description: "Lets your own Fronde node use the sites that you allow, from your browser.",
      icons,
      action: { default_title: "Fronde", default_icon: icons },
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
    if (browser !== "firefox") {
      // The first version whose service worker stays alive while a WebSocket is active.
      return { ...common, minimum_chrome_version: "116" };
    }
    return {
      ...common,
      // In sight after the installation, not in the extensions menu: pairing needs a click on it.
      action: { ...common.action, default_area: "navbar" },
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
  },
  vite: () => ({
    plugins: [
      {
        // WXT names its virtual entry modules after absolute paths, and the bundler writes these
        // names in comments. A package must not hold the directory of the person who built it.
        name: "relative-paths",
        generateBundle(_, bundle) {
          for (const file of Object.values(bundle)) {
            if (file.type === "chunk") file.code = file.code.replaceAll(root, "");
          }
        },
      },
    ],
    build: {
      target: ["chrome116", "firefox140"],
      // Readable output keeps store review simple.
      minify: false,
      // The popup is one script: it needs no preload.
      modulePreload: { polyfill: false },
    },
  }),
  zip: { name: "fronde" },
});
