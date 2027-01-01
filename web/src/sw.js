// Keeps the page for use without a connection. The build fills in the files and a version.
const VERSION = "__VERSION__", FILES = __FILES__;
const NAME = `quick-calc-${VERSION}`;

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES.map((f) => new Request(f, { cache: "reload" })))));
});
self.addEventListener("activate", (e) => {
  e.waitUntil(caches.keys().then((names) => Promise.all(names.filter((n) => n.startsWith("quick-calc-") && n !== NAME).map((n) => caches.delete(n)))));
});
self.addEventListener("fetch", (e) => {
  if (e.request.method !== "GET" || new URL(e.request.url).origin !== location.origin) return;
  e.respondWith(caches.open(NAME).then(async (c) => {
    const kept = await c.match(e.request.mode === "navigate" ? "./" : e.request, { ignoreSearch: true });
    return kept ?? fetch(e.request);
  }));
});
