// Writes `.br` and `.gz` copies beside the built files. The node sends a copy to a browser that
// accepts it, so it does not compress at each request.

import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, gzipSync } from "node:zlib";

const directory = fileURLToPath(new URL("../dist/", import.meta.url));

// Mermaid Tiny is prebundled, including its layout engines. Ship its notices beside the assets.
const tiny = new URL("../node_modules/@mermaid-js/tiny/", import.meta.url);
const notices = ["LICENSE", "THIRD_PARTY_NOTICES"].map((file) => readFileSync(new URL(file, tiny), "utf8"));
writeFileSync(join(directory, "mermaid-notices.txt"), notices.join("\n"));

for (const name of readdirSync(directory, { recursive: true })) {
  if (!/\.(css|html|js|json|svg|webmanifest)$/.test(name)) continue;
  const path = join(directory, name);
  const content = readFileSync(path);
  writeFileSync(`${path}.br`, brotliCompressSync(content));
  writeFileSync(`${path}.gz`, gzipSync(content, { level: 9 }));
}
