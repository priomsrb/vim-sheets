// The workbook, kept in this browser (IndexedDB) and worked on by the engine.
//
// Several browser tabs may be open. Each change happens under a lock, after loading again if another
// tab changed anything, so neither overwrites the other.
import { prepare, start } from "./engine.js";

const channel = new BroadcastChannel("quick-calc");
let db = null, engine = null, seen = null, heard = () => {};
channel.onmessage = () => heard();

/** Calls `f` when another tab changed the workbook. */
export const onChange = (f) => { heard = f; };

const wait = (r) => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error); });

async function open() {
  const r = indexedDB.open("quick-calc", 1);
  r.onupgradeneeded = () => { r.result.createObjectStore("entries"); r.result.createObjectStore("meta"); };
  const d = await wait(r);
  // Lets a later version of this page upgrade the database.
  d.onversionchange = () => { d.close(); db = null; };
  d.onclose = () => { db = null; };
  return d;
}

/** The order of day, month and year here, such as dd/MM/yyyy. */
function datePattern() {
  const letters = { day: "dd", month: "MM", year: "yyyy" };
  const parts = new Intl.DateTimeFormat(undefined, { day: "2-digit", month: "2-digit", year: "numeric", calendar: "gregory", numberingSystem: "latn" }).formatToParts(new Date());
  return parts.map((p) => letters[p.type] ?? p.value.replace(/[^\s./-]/g, "")).join("").trim();
}

async function load() {
  db ??= await open();
  const version = (await wait(db.transaction("meta").objectStore("meta").get("version"))) ?? "";
  if (engine && version === seen) return;
  const store = db.transaction("entries").objectStore("entries");
  const [keys, values] = await Promise.all([wait(store.getAllKeys()), wait(store.getAll())]);
  const entries = keys.map((k, i) => [k, values[i]]);
  await Promise.all(values.map((v) => prepare(v)).filter(Boolean).slice(0, 1));
  engine ??= await start();
  engine({ cmd: "open", entries, dateFormat: datePattern() });
  seen = version;
}

function save(changes) {
  // Which tab is shown is saved, but other browser tabs need not hear of it.
  const news = changes.some(([k]) => k !== "s/active_tab");
  const version = news ? crypto.randomUUID() : seen;
  return new Promise((ok, no) => {
    const t = db.transaction(["entries", "meta"], "readwrite");
    const entries = t.objectStore("entries");
    for (const [k, v] of changes) if (v === null) entries.delete(k); else entries.put(v, k);
    t.objectStore("meta").put(version, "version");
    t.oncomplete = ok;
    t.onabort = t.onerror = () => no(t.error);
  }).then(() => {
    seen = version;
    if (news) channel.postMessage("changed");
  }, (e) => {
    throw `This could not be saved in the browser${e?.name === "QuotaExceededError" ? ", because its storage is full" : `: ${e?.message ?? e}`}`;
  });
}

/** Runs a request that may change something, and saves what it changed. */
export function run(request) {
  return navigator.locks.request("quick-calc", async () => {
    await prepare(JSON.stringify(request));
    await load();
    try {
      let reply, failed;
      try { reply = engine(request); } catch (e) { failed = { e }; }
      // An error in the engine itself leaves it unusable; the saved workbook is fine.
      if (failed && typeof failed.e !== "string") throw failed.e;
      const changes = engine({ cmd: "changes" });
      if (changes.length) await save(changes);
      if (failed) throw failed.e;
      return reply;
    } catch (e) {
      if (typeof e === "string" && !e.startsWith("This could not be saved")) throw e;
      engine = null;
      throw typeof e === "string" ? e : `Something went wrong, and the last step was not done (${e?.message ?? e})`;
    }
  });
}

/** Runs a request that only looks, without waiting for other browser tabs. */
export async function look(request) {
  await prepare(JSON.stringify(request));
  if (!engine) await navigator.locks.request("quick-calc", load);
  return engine(request);
}
