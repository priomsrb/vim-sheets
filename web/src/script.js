// JavaScript formulas. They run in QuickJS, an interpreter inside WebAssembly, and never in the page
// itself: an opened file may hold someone else's formulas, which must not reach the page, the
// network or what is saved here.
import { newQuickJSWASMModuleFromVariant, newVariant } from "quickjs-emscripten-core";
import release from "@jitl/quickjs-wasmfile-release-sync";

const TIME = 250, MEMORY = 64 * 1024 * 1024, STACK = 256 * 1024;
const variant = newVariant(release, { wasmLocation: new URL("quickjs.wasm", import.meta.url).href });

// Runs inside QuickJS. Dates travel as their parts, since JSON has none.
const CALL = `(f, args) => {
  const give = (v) => Array.isArray(v) ? v.map(give) : v && v.date ? new Date(...v.date) : v;
  const v = f(...args.map(give));
  if (v === null || v === undefined) return "null";
  if (typeof v === "boolean" || typeof v === "string") return JSON.stringify({ value: v });
  if (typeof v === "number") return JSON.stringify(Number.isFinite(v) ? { value: v } : { error: "The script returned " + v });
  if (typeof v.getFullYear === "function") {
    const date = [v.getFullYear(), v.getMonth(), v.getDate(), v.getHours(), v.getMinutes(), v.getSeconds()];
    return JSON.stringify(Number.isNaN(date[0]) ? { error: "The script returned an invalid date" } : { value: { date } });
  }
  return JSON.stringify({ error: "The script must return a number, text, true/false or a date" });
}`;

let quick = null, loading = null, runtime = null, context = null, deadline = 0;

/** Loads the interpreter. Formulas are worked out in one go, so this has to happen before. */
export function load() {
  loading ??= newQuickJSWASMModuleFromVariant(variant).then((q) => { quick = q; }, (e) => {
    loading = null;
    throw e;
  });
  return loading;
}

function stop() {
  const old = [context, runtime];
  context = runtime = null;
  try {
    for (const x of old) x?.dispose();
  } catch {
    // It could not clean up after a script, so get a fresh copy.
    quick = loading = null;
    load().catch(() => {});
  }
}

function evaluate(code) {
  if (!quick) return { error: "JavaScript is still loading. Try again in a moment" };
  if (!context) {
    runtime = quick.newRuntime();
    runtime.setMemoryLimit(MEMORY);
    runtime.setMaxStackSize(STACK);
    runtime.setInterruptHandler(() => performance.now() > deadline);
    context = runtime.newContext();
  }
  deadline = performance.now() + TIME;
  let out;
  try {
    const r = context.evalCode(code);
    if (r.error) {
      const e = context.dump(r.error);
      r.error.dispose();
      out = { error: e?.message ? `${e.name}: ${e.message}` : String(e) };
    } else {
      out = { text: context.typeof(r.value) === "string" ? context.getString(r.value) : "null" };
      r.value.dispose();
    }
  } catch (e) {
    out = { error: String(e?.message ?? e) };
  }
  if (out.error !== undefined) {
    if (performance.now() > deadline) out.error = "The script took longer than 250 ms and was stopped";
    // A stopped script may leave its memory in use.
    stop();
  }
  return out;
}

/** Checks a function, or calls it when there are `args`. */
export function run({ source, args }) {
  const r = evaluate(args ? `(${CALL})(${source}, ${JSON.stringify(args)})` : source);
  if (r.error !== undefined) return { error: r.error };
  try {
    const v = args ? JSON.parse(r.text) : null;
    return typeof v?.error === "string" ? { error: v.error } : { value: v?.value ?? null };
  } catch {
    return { error: "The script gave no usable answer" };
  }
}
