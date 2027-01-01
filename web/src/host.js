// Stands in for the desktop app, so that ui/app.js works unchanged in a browser: it answers the same
// calls with the engine as WebAssembly, the browser's storage and the browser's clipboard.
import { ask } from "./ai.js";
import { look, onChange, run } from "./book.js";
import { setup } from "./setup.js";

const RATES = "https://open.er-api.com/v6/latest/USD";
const listeners = {};
const listen = (name, f) => { (listeners[name] ??= []).push(f); };
const emit = (name, payload) => listeners[name]?.forEach((f) => f({ payload }));
onChange(() => emit("changed"));

async function updateRates() {
  let body;
  try {
    const r = await fetch(RATES, { signal: AbortSignal.timeout(10000), referrerPolicy: "no-referrer" });
    body = await r.json();
  } catch {
    throw "Could not download exchange rates. Check your connection";
  }
  await run({ cmd: "rates", body });
}

function showTheme(theme) {
  localStorage.setItem("quick-calc-theme", theme);
  if (theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = theme;
}
showTheme(localStorage.getItem("quick-calc-theme") ?? "system");

// ------------------------------------------------------------------ clipboard

let copied = null, pasted = null;

async function copy(request) {
  copied = await look({ cmd: "copy", ...request });
  const blob = (type, text) => new Blob([text], { type });
  try {
    await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob("text/plain", copied.text), "text/html": blob("text/html", copied.html) })]);
  } catch {
    try { await navigator.clipboard.writeText(copied.text); } catch { throw "The browser did not allow copying to other programs. Pasting here still works"; }
  }
}

/** What Ctrl+V brought, or for `p` the clipboard if this page may read it, or the last copy here. */
async function readClipboard() {
  let data = pasted;
  pasted = null;
  if (!data) {
    const state = await navigator.permissions?.query({ name: "clipboard-read" }).then((p) => p.state, () => "prompt") ?? "prompt";
    if (state === "granted" || (!copied && state === "prompt")) {
      try {
        const items = await navigator.clipboard.read();
        const get = async (type) => { const i = items.find((x) => x.types.includes(type)); return i ? (await i.getType(type)).text() : ""; };
        data = { html: await get("text/html"), text: await get("text/plain") };
      } catch { /* fall back to the last copy */ }
    }
    data ??= copied;
  }
  if (!data) throw "The browser did not allow reading the clipboard. Use Ctrl+V";
  // Programs may change the HTML they pass on. If the text is still ours, so are the formulas.
  const same = (a, b) => a.replace(/\r/g, "").trimEnd() === b.replace(/\r/g, "").trimEnd();
  if (copied && !data.html.includes("data-quick-calc") && data.text && same(data.text, copied.text)) data = copied;
  return look({ cmd: "contents", html: data.html, text: data.text });
}

// ------------------------------------------------------------------ files

async function exportFile() {
  const text = await look({ cmd: "export" }), a = document.createElement("a"), d = new Date();
  a.href = URL.createObjectURL(new Blob([text], { type: "application/json" }));
  a.download = `quick-calc-${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}.json`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  return `Saved a copy as ${a.download}`;
}

/** Lets the user pick a file. Nothing happens when they cancel. */
function importFile(tab) {
  const input = document.createElement("input");
  input.type = "file";
  input.accept = ".json,application/json";
  return new Promise((ok, no) => {
    input.oncancel = () => ok("");
    input.onchange = async () => {
      try {
        const file = input.files[0];
        await run({ cmd: "import", text: await file.text() });
        await run({ cmd: "log", tab, source: "you", input: `import ${file.name}`, output: "Replaced everything with this file. To go back: undo", ok: true });
        emit("changed");
        ok(`Opened ${file.name}. To go back: undo`);
      } catch (e) { no(e); }
    };
    input.click();
  });
}

// ------------------------------------------------------------------ the calls that app.js makes

const calls = {
  async sync(x) {
    const d = await run({ cmd: "sync", ...x });
    showTheme(d.config.theme);
    return d;
  },
  edit(x) {
    // Asks the browser not to clear the workbook when it runs low on space.
    navigator.storage?.persisted?.().then((kept) => kept || navigator.storage.persist());
    return run({ cmd: "edit", ...x });
  },
  async exec({ tab, line, log }) {
    let reply;
    try {
      if (/^\s*rates\s+update\s*$/i.test(line)) await updateRates();
      reply = await run({ cmd: "exec", tab, line });
      if (reply.code === "#RATES" && await look({ cmd: "rates_due" })) {
        await updateRates();
        reply = await run({ cmd: "exec", tab, line });
      }
    } catch (e) {
      if (typeof e !== "string") throw e;
      reply = { ok: false, output: e, tab: null, select: null };
    }
    if (log && !/^\s*cls\s*$/i.test(line)) await run({ cmd: "log", tab, source: "you", input: line, output: reply.output, ok: reply.ok });
    return reply;
  },
  ai: (x) => ask(x, emit, setup),
  peek: (x) => look({ cmd: "peek", ...x }),
  complete: (x) => look({ cmd: "complete", ...x }),
  copy,
  read_clipboard: readClipboard,
  ready: () => Math.round(performance.now()),
  hide: () => "Everything is saved. You can close this browser tab",
};

window.quickCalc = {
  invoke: async (name, x) => calls[name](x),
  listen,
  web: {
    setup,
    exportFile,
    importFile,
    /** Takes the content of a paste event for the next read. */
    offer(data) { pasted = { html: data.getData("text/html"), text: data.getData("text/plain") }; },
  },
};

async function keepRatesFresh() {
  try {
    if (await look({ cmd: "rates_due" })) {
      await updateRates();
      emit("changed");
    }
  } catch { /* offline; the last rates still work */ }
}
addEventListener("load", () => {
  setTimeout(keepRatesFresh, 300);
  setInterval(keepRatesFresh, 600000);
  // Keeps a copy of the page, so that it opens without a connection.
  navigator.serviceWorker?.register("sw.js").catch((e) => console.warn(e));
});
