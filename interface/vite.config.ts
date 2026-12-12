import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { VitePWA } from "vite-plugin-pwa";
import { defineConfig } from "vitest/config";

// The server of `mise run dev`.
const NODE = "http://127.0.0.1:8484";

// The file viewer's editor, its languages and its CSV parser. The page loads them when a file
// needs them, so the service worker does not fetch them all in advance.
const VIEWER = /node_modules\/(@codemirror|@lezer|papaparse)\/|components\/files\/(CodeViewer|CsvTable)/;

export default defineConfig({
  plugins: [
    react(),
    tailwindcss(),
    VitePWA({
      // `main.tsx` registers the worker itself: a new build is taken at the next load, instead of
      // reloading the page under the user's fingers.
      injectRegister: false,
      registerType: "autoUpdate",
      // The browser fetches the manifest with the cookies: behind a central, a node answers
      // nothing without them.
      useCredentials: true,
      manifest: {
        name: "Fronde",
        short_name: "Fronde",
        description: "Le chat de ton nœud Fronde.",
        lang: "fr",
        start_url: "/",
        display: "standalone",
        background_color: "#171717",
        theme_color: "#171717",
        icons: [
          { src: "/icon-192.png", sizes: "192x192", type: "image/png" },
          { src: "/icon-512.png", sizes: "512x512", type: "image/png" },
          // The drawing stays within the circle a mask keeps.
          { src: "/icon-512.png", sizes: "512x512", type: "image/png", purpose: "maskable" },
        ],
      },
      workbox: {
        // The page's own files, so that it opens at once; the conversation comes over `/ws`.
        globPatterns: ["**/*.{js,css,html,svg,png}"],
        globIgnores: ["assets/viewer/**", "assets/diagrams/**"],
        // Drop the cached files of earlier builds.
        cleanupOutdatedCaches: true,
        dontCacheBustURLsMatching: /^assets\//,
        navigateFallback: "index.html",
        // Only the pages the node serves with it: anything else goes to the node. `/sign-in`
        // goes there too: a central answers it when the session ended.
        navigateFallbackAllowlist: [/^\/(?:threads|new|t\/\d+|connections|settings)?(?:\?.*)?$/],
      },
    }),
  ],
  build: {
    rolldownOptions: {
      output: {
        chunkFileNames: (chunk) => {
          if (chunk.moduleIds.some((id) => id.includes("/@mermaid-js/tiny/"))) return "assets/diagrams/[name]-[hash].js";
          return chunk.moduleIds.some((id) => VIEWER.test(id)) ? "assets/viewer/[name]-[hash].js" : "assets/[name]-[hash].js";
        },
      },
    },
  },
  server: {
    host: "127.0.0.1",
    port: 5173,
    strictPort: true,
    // Vite serves the pages; the node answers the chat's socket and the sign-in forms. The
    // `Host` header stays the page's, which the node compares with `Origin`.
    proxy: {
      "/ws": { target: NODE, ws: true, changeOrigin: false },
      "/auth": { target: NODE, changeOrigin: false },
    },
  },
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test-setup.ts"],
    // A test that types in a whole page takes several seconds on a loaded machine.
    testTimeout: 30_000,
  },
});
