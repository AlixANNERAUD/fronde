// Runs beside the wrapper, in the extension's isolated world: the page cannot reach the background
// page itself.
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";

export default defineUnlistedScript(() => {
  const marked = globalThis as unknown as { frondeRelay?: boolean; browser?: typeof chrome };
  if (!marked.frondeRelay) {
    marked.frondeRelay = true;
    const runtime = (marked.browser ?? chrome).runtime;
    window.addEventListener("message", (event) => {
      const report = (event.data as { frondeRecord?: unknown } | null)?.frondeRecord;
      if (event.source === window && report) void runtime.sendMessage({ kind: "record", report });
    });
  }
});
