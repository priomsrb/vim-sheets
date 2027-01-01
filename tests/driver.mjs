// Drives a page of Quick Calc through the browser debugging protocol, for the window tests.
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const result = { passed: 0, failed: [] };
export function is(got, want, what) {
  if (JSON.stringify(got) === JSON.stringify(want)) result.passed++;
  else result.failed.push(`${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
}
export async function until(f, want, what, ms = 3000) {
  const end = Date.now() + ms;
  let got;
  do { got = await f(); if (JSON.stringify(got) === JSON.stringify(want)) break; await sleep(50); } while (Date.now() < end);
  is(got, want, what);
}
export function report() {
  console.log(`${result.passed} passed, ${result.failed.length} failed`);
  for (const f of result.failed) console.log(`  FAILED ${f}`);
  return result.failed.length ? 1 : 0;
}

/** Starts Chrome without a window, on a profile of its own. */
export function chrome(dir, port) {
  const exe = process.env.CHROME ?? "C:/Program Files/Google/Chrome/Application/chrome.exe";
  return spawn(exe, ["--headless=new", `--remote-debugging-port=${port}`, `--user-data-dir=${dir}`, "--no-first-run", "--no-default-browser-check", "--window-size=1100,760", "--lang=en-AU", "about:blank"], { stdio: "ignore" });
}

const CODES = { Escape: 27, Enter: 13, Tab: 9, Delete: 46, ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, F1: 112, F2: 113 };
const NAMES = { Esc: "Escape", CR: "Enter", Up: "ArrowUp", Down: "ArrowDown", Left: "ArrowLeft", Right: "ArrowRight", Del: "Delete" };

/** Connects to the first page, or to the one with this id. */
export async function attach(port, { id: wanted, web = false } = {}) {
  let ws, id = 0;
  const waiting = new Map(), problems = [], handlers = {};
  for (let i = 0; !ws; i++) {
    if (i === 100) throw new Error("The app did not start");
    try {
      const page = (await (await fetch(`http://127.0.0.1:${port}/json`)).json()).find((p) => p.type === "page" && (!wanted || p.id === wanted));
      if (page) {
        const s = new WebSocket(page.webSocketDebuggerUrl);
        await new Promise((ok, no) => { s.onopen = ok; s.onerror = no; });
        ws = s;
      }
    } catch { /* not up yet */ }
    if (!ws) await sleep(100);
  }
  ws.onmessage = (m) => {
    const d = JSON.parse(m.data);
    if (d.id) waiting.get(d.id)?.(d);
    handlers[d.method]?.(d.params);
    if (d.method === "Runtime.exceptionThrown") problems.push(d.params.exceptionDetails.exception?.description ?? "exception");
    if (d.method === "Log.entryAdded") {
      const text = d.params.entry.text.slice(0, 300);
      if (/Content Security Policy/.test(text)) problems.push(text); else console.log("  log:", text);
    }
    if (d.method === "Runtime.consoleAPICalled") {
      const text = d.params.args.map((a) => a.value ?? a.description).join(" ");
      if (d.params.type === "error") problems.push(text); else console.log("  page:", text);
    }
  };
  const send = (method, params = {}) => new Promise((ok) => {
    ws.send(JSON.stringify({ id: ++id, method, params }));
    waiting.set(id, (d) => { waiting.delete(d.id); ok(d.result ?? d); });
  });
  async function js(expression) {
    const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true });
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? String(r.exceptionDetails.exception?.value ?? "script failed"));
    return r.result?.value;
  }
  const settle = async () => { await js("queue"); await sleep(25); await js("queue"); };
  async function key(k, { ctrl = false, shift = false, alt = false } = {}) {
    const code = CODES[k] ?? (/[a-z0-9]/i.test(k) ? k.toUpperCase().charCodeAt(0) : 0);
    const text = k.length === 1 && !ctrl && !alt ? k : k === "Enter" ? "\r" : undefined;
    const p = { key: k, code: /^[a-z]$/i.test(k) ? `Key${k.toUpperCase()}` : undefined, windowsVirtualKeyCode: code, modifiers: (alt ? 1 : 0) + (ctrl ? 2 : 0) + (shift ? 8 : 0), text };
    // The protocol does not turn Ctrl+V into a paste by itself.
    const commands = web && ctrl && k === "v" ? ["paste"] : undefined;
    await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...p, commands });
    await send("Input.dispatchKeyEvent", { type: "keyUp", ...p, text: undefined });
  }
  /** Presses keys one by one: "3jdd", with names such as <Esc> and <C-v>. */
  async function keys(s) {
    for (const [, name, ch] of s.matchAll(/<([^>]+)>|(.)/gs)) {
      if (ch) await key(ch);
      else if (name === "lt") await key("<");
      else if (/^C-/.test(name)) await key(name.slice(2), { ctrl: true });
      else if (/^S-/.test(name)) await key(name.slice(2), { shift: true });
      else if (/^A-/.test(name)) await key(name.slice(2), { alt: true });
      else await key(NAMES[name] ?? name);
    }
    await settle();
  }
  const type = (s) => send("Input.insertText", { text: s });
  const mouse = (type, x, y, o = {}) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: 1, clickCount: 1, ...o });
  const spot = (r, c) => js(`(() => { const b = sheet.getBoundingClientRect(); return [b.left + HEAD_W + colX(${c}) - grid.scrollLeft + 20, b.top + HEAD_H + ${r} * ROW_H - grid.scrollTop + 10]; })()`);
  return {
    send, js, settle, key, keys, type, mouse, spot, problems,
    on: (method, f) => { handlers[method] = f; },
    close: () => ws.close(),
    async start() {
      for (const d of ["Runtime", "Log", "Page"]) await send(`${d}.enable`);
      await send("Emulation.setFocusEmulationEnabled", { enabled: true });
    },
    async enter(s) { await keys("s"); await type(s); await keys("<CR><Esc>"); },
    async command(s) { await keys(":"); await type(s); await keys("<CR>"); await keys("<Esc>"); },
    async click(r, c, o) { const [x, y] = await spot(r, c); await mouse("mousePressed", x, y, o); await mouse("mouseReleased", x, y, o); await settle(); },
    async dragTo(a, b) { const p = await spot(...a), q = await spot(...b); await mouse("mousePressed", ...p); await mouse("mouseMoved", ...q); await mouse("mouseReleased", ...q); await settle(); },
    shown: (name) => js(`(() => { const t = [...S.cells.values()].find(x => cellName(x.row, x.col) === "${name}"); return t?.display ?? ""; })()`),
    cursor: () => js("cellName(S.cur.r, S.cur.c)"),
    async shot(name) {
      const shots = process.env.SHOTS;
      if (!shots) return;
      mkdirSync(shots, { recursive: true });
      const r = await send("Page.captureScreenshot", { format: "png" });
      writeFileSync(join(shots, `${name}.png`), Buffer.from(r.data, "base64"));
    },
  };
}
