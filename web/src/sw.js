// Keeps the page for use without a connection. The build fills in the files and a version.
const VERSION = "__VERSION__", FILES = __FILES__;
const NAME = `quick-calc-${VERSION}`;

// A new version takes over as soon as it is complete, so the next reload shows it. Otherwise the
// browser would hold it back until every tab with the old one is closed.
self.addEventListener("install", (e) => {
  self.skipWaiting();
  e.waitUntil(caches.open(NAME).then((c) => c.addAll(FILES.map((f) => new Request(f, { cache: "reload" })))));
});
// The version before it is kept too, for the parts that tabs still open may load later.
self.addEventListener("activate", (e) => {
  e.waitUntil(caches.keys().then((names) => Promise.all(names.filter((n) => n.startsWith("quick-calc-") && n !== NAME).slice(0, -1).map((n) => caches.delete(n)))));
});
self.addEventListener("fetch", (e) => {
  if (e.request.method !== "GET" || new URL(e.request.url).origin !== location.origin) return;
  e.respondWith(caches.open(NAME).then(async (c) => {
    const kept = await c.match(e.request.mode === "navigate" ? "./" : e.request, { ignoreSearch: true });
    return kept ?? (await caches.match(e.request, { ignoreSearch: true })) ?? fetch(e.request);
  }));
});
