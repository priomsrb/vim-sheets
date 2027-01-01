// The Rust engine as WebAssembly. Texts go in and out as JSON; crates/web is the other side.
import * as script from "./script.js";

const encoder = new TextEncoder(), decoder = new TextDecoder();
let compiled = null;

async function compile() {
  const url = new URL("engine.wasm", import.meta.url);
  try {
    return await WebAssembly.compileStreaming(fetch(url));
  } catch {
    // Some hosts send the wrong file type.
    return WebAssembly.compile(await (await fetch(url)).arrayBuffer());
  }
}

/** Starts an empty engine and returns a function that runs requests on it. */
export async function start() {
  compiled ??= compile().catch((e) => { compiled = null; throw e; });
  let x;
  const put = (text, head = 0) => {
    const bytes = encoder.encode(text), p = x.alloc(bytes.length + head);
    // Looked up each time, because the memory moves when it grows.
    new Uint8Array(x.memory.buffer).set(bytes, p + head);
    if (head) new DataView(x.memory.buffer).setUint32(p, bytes.length, true);
    return [p, bytes.length + head];
  };
  const text = (p, n) => decoder.decode(new Uint8Array(x.memory.buffer, p, n));
  const host = {
    now: () => { const d = new Date(); return Date.UTC(d.getFullYear(), d.getMonth(), d.getDate(), d.getHours(), d.getMinutes(), d.getSeconds()) / 86400000; },
    unix_now: () => Date.now() / 1000,
    random: () => Math.random(),
    script: (p, n) => put(JSON.stringify(script.run(JSON.parse(text(p, n)))), 4)[0],
  };
  x = (await WebAssembly.instantiate(await compiled, { host })).exports;
  return (request) => {
    const p = x.call(...put(JSON.stringify(request)));
    const n = new DataView(x.memory.buffer).getUint32(p, true);
    const reply = JSON.parse(text(p + 4, n));
    x.free(p, n + 4);
    if (reply.error !== undefined) throw reply.error;
    return reply.value;
  };
}

const USES_SCRIPT = /\bjs\s*\(|\bdef\s|"body"/i;
/** Loads JavaScript when this text may need it, and not for everyone. */
export const prepare = (text) => (USES_SCRIPT.test(text) ? script.load() : undefined);
