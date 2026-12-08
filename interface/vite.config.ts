import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// The server of `mise run dev`.
const NODE = "http://127.0.0.1:8484";

export default defineConfig({
  plugins: [react(), tailwindcss()],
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
  },
});
