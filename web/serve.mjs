// A small server for trying the web version on this computer.
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join } from "node:path";

const TYPES = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".png": "image/png", ".webmanifest": "application/manifest+json" };

export function serve(port = 0, dist = join(import.meta.dirname, "dist")) {
  const server = createServer(async (q, s) => {
    const name = new URL(q.url, "http://x").pathname.slice(1) || "index.html";
    try {
      if (!/^[\w.-]+$/.test(name) || name.startsWith(".")) throw 0;
      const body = await readFile(join(dist, name));
      s.writeHead(200, { "content-type": TYPES[extname(name)] ?? "application/octet-stream", "cache-control": "no-cache" }).end(body);
    } catch { s.writeHead(404).end("Not found"); }
  });
  return new Promise((ok) => server.listen(port, "127.0.0.1", () => ok({ server, url: `http://localhost:${server.address().port}/` })));
}
if (process.argv[1] === import.meta.filename) console.log(`Open ${(await serve(8123)).url}`);
