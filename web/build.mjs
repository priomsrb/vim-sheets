// Builds the web version into web/dist, which any static host can serve.
// Run with: npm run web          (add --serve to open it on this computer)
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { build } from "esbuild";
import { serve } from "./serve.mjs";

const here = import.meta.dirname, root = join(here, ".."), dist = join(here, "dist");
const read = (...p) => readFileSync(join(root, ...p), "utf8").replaceAll("\r\n", "\n");
/** Replaces text that has to be there, so that a change in ui/ cannot quietly break this. */
function swap(text, from, to) {
  if (text.split(from).length !== 2) throw new Error(`Expected exactly one: ${from}`);
  return text.replace(from, () => to);
}

// Its own target folder, so that it can build while the desktop app does.
execFileSync("cargo", ["build", "--profile", "web", "-p", "qcalc-web", "--target", "wasm32-unknown-unknown", "--target-dir", "target/web"], { cwd: root, stdio: "inherit" });

rmSync(dist, { recursive: true, force: true });
mkdirSync(dist, { recursive: true });
await build({
  entryPoints: [join(here, "src/host.js")], outdir: dist, bundle: true, splitting: true, format: "esm", minify: true,
  target: ["chrome120", "firefox120", "safari17"], chunkNames: "part-[hash]", logLevel: "warning",
});
cpSync(join(root, "target/web/wasm32-unknown-unknown/web/qcalc_web.wasm"), join(dist, "engine.wasm"));
const quickjs = dirname(createRequire(import.meta.url).resolve("@jitl/quickjs-wasmfile-release-sync"));
cpSync(join(quickjs, "emscripten-module.wasm"), join(dist, "quickjs.wasm"));
cpSync(join(root, "app/icons/icon.png"), join(dist, "icon.png"));
cpSync(join(root, "ui/app.js"), join(dist, "app.js"));

// The theme can be chosen here, while the desktop app changes what its window prefers.
let css = read("ui/style.css");
const dark = /@media \(prefers-color-scheme: dark\) \{\n  :root (\{[^}]*\})\n\}/.exec(css);
css = swap(css, dark[0], `@media (prefers-color-scheme: dark) {\n  :root:not([data-theme=light]) ${dark[1]}\n}\n:root[data-theme=dark] ${dark[1]}`);
writeFileSync(join(dist, "style.css"), `${css}\n${read("web/web.css")}`);

const policy = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' https://open.er-api.com https://api.anthropic.com; base-uri 'none'; form-action 'none'; object-src 'none'";
let page = read("ui/index.html");
page = swap(page, `<title>`, `<meta http-equiv="Content-Security-Policy" content="${policy}">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="description" content="A spreadsheet calculator with vim keys, units, currencies and dates. Your sheets stay in your browser.">
<link rel="manifest" href="manifest.webmanifest">
<link rel="icon" href="icon.png">
<title>`);
page = swap(page, `<script src="app.js" defer>`, `<script type="module" src="host.js"></script>\n<script src="app.js" defer>`);
writeFileSync(join(dist, "index.html"), page);
writeFileSync(join(dist, "manifest.webmanifest"), JSON.stringify({
  name: "Quick Calc", short_name: "Quick Calc", start_url: "./", display: "standalone",
  background_color: "#ffffff", theme_color: "#f3f3f2", icons: [{ src: "icon.png", sizes: "any", type: "image/png" }],
}));

const files = readdirSync(dist).sort(), hash = createHash("sha256");
for (const f of files) hash.update(f).update(readFileSync(join(dist, f)));
writeFileSync(join(dist, "sw.js"), read("web/src/sw.js").replace("__VERSION__", hash.digest("hex").slice(0, 12)).replace("__FILES__", JSON.stringify(["./", ...files.filter((f) => f !== "index.html")])));
console.log(`Built ${dist}`);
if (process.argv.includes("--serve")) console.log(`Open ${(await serve(8123)).url}`);
