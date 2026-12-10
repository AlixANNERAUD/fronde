// Builds dist/chromium and dist/firefox. Each entry is one self-contained script: content scripts
// and Firefox's event page cannot import modules.
import { cp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { build } from "vite";
import { manifest } from "./manifest.ts";

const root = fileURLToPath(new URL(".", import.meta.url));
const entries: Record<string, string> = {
  background: "src/background.ts",
  popup: "src/popup/popup.ts",
  page: "src/content/page.ts",
  relay: "src/content/relay.ts",
  wrapper: "src/content/wrapper.ts",
};

const scripts = `${root}dist/scripts`;
// `dist/signed` stays: Mozilla signs a version only once.
for (const built of ["scripts", "chromium", "firefox"]) {
  await rm(`${root}dist/${built}`, { recursive: true, force: true });
}
for (const [name, entry] of Object.entries(entries)) {
  await build({
    configFile: false,
    root,
    logLevel: "warn",
    build: {
      outDir: scripts,
      emptyOutDir: false,
      target: ["chrome116", "firefox140"],
      // Readable output keeps store review simple.
      minify: false,
      rollupOptions: {
        input: `${root}${entry}`,
        output: { format: "iife", entryFileNames: `${name}.js` },
      },
    },
  });
}

const { version } = JSON.parse(await readFile(`${root}package.json`, "utf8"));
for (const family of ["chromium", "firefox"] as const) {
  const output = `${root}dist/${family}`;
  await mkdir(output, { recursive: true });
  await cp(scripts, output, { recursive: true });
  await cp(`${root}icons`, `${output}/icons`, { recursive: true });
  for (const file of ["popup.html", "popup.css"]) {
    await cp(`${root}src/popup/${file}`, `${output}/${file}`);
  }
  await writeFile(`${output}/manifest.json`, `${JSON.stringify(manifest(family, version), null, 2)}\n`);
}
await rm(scripts, { recursive: true });
console.log("Built dist/chromium and dist/firefox");
