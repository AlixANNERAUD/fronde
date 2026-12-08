import { Gate } from "../src/gate.ts";

/** A gate over memory. `granted` are the patterns that the browser holds. */
export function memoryGate(
  approved: string[] = [],
  granted: string[] = ["<all_urls>"],
  enforce?: (origins: string[]) => Promise<void>,
): Gate {
  let origins = [...approved];
  return new Gate({
    load: async () => origins,
    save: async (next) => {
      origins = next;
    },
    contains: async (pattern) => granted.includes("<all_urls>") || granted.includes(pattern),
    ...(enforce && { enforce }),
  });
}
