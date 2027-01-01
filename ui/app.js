// The Quick Calc window. Calculation, storage and undo live in the Rust engine; this file draws
// the grid and console and turns keys and clicks into commands. The web version uses it too, where
// web/src/host.js answers in place of the desktop app.
"use strict";

const { invoke, listen, web } = window.quickCalc ?? { ...window.__TAURI__.core, ...window.__TAURI__.event };
const MAC = !!web && /^Mac/.test(navigator.platform);
const $ = (id) => document.getElementById(id);

const ROW_H = 24, HEAD_W = 48, HEAD_H = 24, COL_W = 110;
const MAX_ROW = 999999, MAX_COL = 18277;
const COLORS = ["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "gray"];
// A web address may be shared with other pages, so there the names say whose they are.
const [CONSOLE_KEY, HEIGHT_KEY, WIDTH_KEY] = ["console", "console-height", "console-width"].map((k) => (web ? `quick-calc-${k}` : k));

const S = {
  tabs: [], tab: null, cells: new Map(), widths: {}, config: { vim: "on" }, console: [], rates: null,
  cur: { r: 0, c: 0 }, anchor: null, lineMode: false, // a selection runs from anchor to cur
  places: new Map(), // where the cursor was in each tab
  used: { r: 0, c: 0 }, byRow: new Map(),
  count: "", pending: "", search: "", repeat: null, message: null,
};
const key = (r, c) => r * 32768 + c;
const at = (r, c) => S.cells.get(key(r, c));
const clamp = (n, lo, hi) => Math.max(lo, Math.min(hi, n));

function colName(c) {
  let s = "";
  for (c += 1; c > 0; c = Math.floor((c - 1) / 26)) s = String.fromCharCode(65 + ((c - 1) % 26)) + s;
  return s;
}
const cellName = (r, c) => colName(c) + (r + 1);
function rectName(x) {
  const a = cellName(x.r0, x.c0), b = cellName(x.r1, x.c1);
  return a === b ? a : `${a}:${b}`;
}

// ------------------------------------------------------------------ talking to the engine

// Requests run one after another, so quick typing cannot overtake a slower edit.
let queue = Promise.resolve();
function task(fn) {
  const run = queue.then(fn);
  queue = run.catch((e) => say(String(e), true));
  return queue;
}

async function pull(tab = S.tab, full = false) {
  const d = await invoke("sync", { tab, full });
  if (d.tab !== S.tab) {
    if (S.tab !== null) S.places.set(S.tab, { cur: S.cur, top: grid.scrollTop, left: grid.scrollLeft });
    const p = S.places.get(d.tab);
    S.tab = d.tab;
    S.cur = p ? p.cur : { r: 0, c: 0 };
    S.anchor = null;
    recall = -1; // each tab has its own console
    S.goTo = p ? { top: p.top, left: p.left } : { top: 0, left: 0 };
  }
  if (d.full) S.cells.clear();
  for (const [r, c] of d.removed) S.cells.delete(key(r, c));
  for (const c of d.cells) S.cells.set(key(c.row, c.col), c);
  Object.assign(S, { tabs: d.tabs, widths: d.widths, config: d.config, rates: d.rates_day });
  if (d.full || d.cells.length || d.removed.length) index();
  if (d.hotkey_error && d.hotkey_error !== S.hotkeyError) say(d.hotkey_error, true);
  S.hotkeyError = d.hotkey_error;
  drawTabs();
  drawConsole(d.console);
  placeConsole();
  resize();
  if (S.goTo) {
    grid.scrollTop = S.goTo.top;
    grid.scrollLeft = S.goTo.left;
    S.goTo = null;
  }
  draw();
}

/** Which cells have content, by row, for moving between them. */
function index() {
  S.byRow = new Map();
  S.used = { r: 0, c: 0 };
  for (const x of S.cells.values()) {
    S.used.r = Math.max(S.used.r, x.row);
    S.used.c = Math.max(S.used.c, x.col);
    if (!x.input) continue;
    if (!S.byRow.has(x.row)) S.byRow.set(x.row, []);
    S.byRow.get(x.row).push(x.col);
  }
  for (const list of S.byRow.values()) list.sort((a, b) => a - b);
}

const edit = (label, ...edits) => task(async () => {
  await invoke("edit", { label, edits });
  await pull();
});

/** Runs a console command. `log` shows it in this tab's console, and below when it leads to another tab. */
const exec = (line, log = false) => task(async () => {
  const r = await invoke("exec", { tab: S.tab, line, log });
  if (!log || (r.tab ?? S.tab) !== S.tab) say(r.output.split("\n")[0], !r.ok);
  await pull(r.tab ?? S.tab);
  if (r.select) {
    const s = r.select, one = s.r0 === s.r1 && s.c0 === s.c1;
    S.anchor = one ? null : { r: s.r1, c: s.c1 };
    S.lineMode = false;
    move(s.r0, s.c0, !one);
  }
  return r;
});

/** Asks Claude to work on the sheet. It carries on in the background, outside the queue. */
const askAi = (line) => task(async () => {
  await invoke("ai", { tab: S.tab, rect: selection(), line });
  await pull();
});
let aiSince = 0, aiTimer = 0;
listen("ai", ({ payload: { text } }) => {
  if (!text || !aiTimer) {
    clearInterval(aiTimer);
    aiSince = Date.now();
    aiTimer = text ? setInterval(() => drawAi(), 1000) : 0;
  }
  drawAi(text);
});
function drawAi(text = $("ai").dataset.text) {
  $("ai").hidden = !text;
  $("ai").dataset.text = text ?? "";
  $("ai-text").textContent = `AI: ${text}... ${Math.round((Date.now() - aiSince) / 1000)} s`;
}
$("ai-stop").onclick = () => { askAi("ai stop"); line.focus(); };

const hide = () => invoke("hide").then((m) => { if (m) say(m); });
const file = (what) => web[`${what}File`](S.tab).then((m) => say(m), (e) => say(String(e), true));

function say(text, bad = false) {
  S.message = text ? { text, bad } : null;
  drawStatus();
}

// ------------------------------------------------------------------ geometry

const grid = $("grid"), sheet = $("sheet"), body = $("body");
const width = (c) => S.widths[c] ?? COL_W;

/** Left edge of a column. Only columns with a set width need adding up. */
function colX(c) {
  let x = c * COL_W;
  for (const k in S.widths) if (+k < c) x += S.widths[k] - COL_W;
  return x;
}
function colAt(x) {
  let lo = 0, hi = MAX_COL;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (colX(mid) <= x) lo = mid; else hi = mid - 1;
  }
  return lo;
}
/** How far the sheet can be scrolled: a little past the data and the cursor. */
function limits() {
  return {
    r: Math.min(MAX_ROW, Math.max(S.used.r + 50, S.cur.r + 30, 99)),
    c: Math.min(MAX_COL, Math.max(S.used.c + 8, S.cur.c + 5, 25)),
  };
}
function resize() {
  const l = limits();
  // The sheet sticks to the window while the space around it scrolls.
  sheet.style.width = `${grid.clientWidth}px`;
  sheet.style.height = `${grid.clientHeight}px`;
  $("space").style.height = `${HEAD_H + (l.r + 1) * ROW_H}px`;
  $("space").style.width = `${HEAD_W + colX(l.c + 1)}px`;
}
function selection() {
  const a = S.anchor ?? S.cur, b = S.cur;
  const x = { r0: Math.min(a.r, b.r), r1: Math.max(a.r, b.r), c0: Math.min(a.c, b.c), c1: Math.max(a.c, b.c) };
  if (S.anchor && S.lineMode) Object.assign(x, { c0: 0, c1: Math.max(S.used.c, 0) });
  return x;
}

// ------------------------------------------------------------------ drawing

const ruler = document.createElement("canvas").getContext("2d");
ruler.font = '13px "Segoe UI", sans-serif';
const measured = new Map();
function textWidth(s) {
  let w = measured.get(s);
  if (w === undefined) {
    if (measured.size > 20000) measured.clear();
    measured.set(s, (w = ruler.measureText(s).width));
  }
  return w;
}

function el(cls, style, text) {
  const e = document.createElement("div");
  e.className = cls;
  for (const k in style) e.style[k] = typeof style[k] === "number" ? `${style[k]}px` : style[k];
  if (text !== undefined) e.textContent = text;
  return e;
}

/** Black or white, whichever reads better on a custom color. */
function inkFor(hex) {
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return r * 0.299 + g * 0.587 + b * 0.114 > 140 ? "#1d1d1b" : "#ffffff";
}

let frame = 0;
function draw() {
  if (!frame) frame = requestAnimationFrame(paint);
}
function paint() {
  frame = 0;
  const top = grid.scrollTop, left = grid.scrollLeft;
  const w = grid.clientWidth, h = grid.clientHeight;
  const r0 = Math.floor(top / ROW_H), r1 = Math.min(MAX_ROW, Math.ceil((top + h - HEAD_H) / ROW_H));
  const c0 = colAt(left), c1 = Math.min(MAX_COL, colAt(left + w - HEAD_W));
  const X = (c) => HEAD_W + colX(c) - left, Y = (r) => HEAD_H + r * ROW_H - top;
  const sel = selection();
  const back = [], lines = [], cells = [], heads = [], sides = [];
  for (let c = c0; c <= c1; c++) {
    lines.push(el("vl", { left: X(c + 1) - 1 }));
    const on = c >= sel.c0 && c <= sel.c1;
    heads.push(el(on ? "head on" : "head", { left: X(c), width: width(c) - 1, height: HEAD_H - 1 }, colName(c)));
  }
  for (let r = r0; r <= r1; r++) {
    lines.push(el("hl", { top: Y(r + 1) - 1 }));
    const on = r >= sel.r0 && r <= sel.r1;
    sides.push(el(on ? "head on" : "head", { top: Y(r), width: HEAD_W - 1, height: ROW_H - 1 }, String(r + 1)));
    // Start left of the window, because long text may run into view.
    const from = (S.byRow.get(r) ?? []).findLast((c) => c < c0);
    for (let c = from ?? c0; c <= c1; c = c === from ? c0 : c + 1) {
      const x = at(r, c);
      if (!x) continue;
      if (x.bg) {
        const named = COLORS.includes(x.bg);
        back.push(el("fill", { left: X(c), top: Y(r), width: width(c), height: ROW_H, background: named ? `var(--${x.bg})` : x.bg }));
      }
      if (!x.input) continue;
      let wide = width(c) - 1, text = x.display;
      const need = textWidth(text) + 15;
      if (need > wide) {
        if (x.kind === "text") {
          for (let k = c + 1; wide < need && k <= c1 + 1 && !at(r, k)?.input; k++) wide += width(k);
        } else if (x.kind !== "error") {
          // Cutting off digits would show a wrong number.
          text = "#".repeat(Math.max(1, Math.floor((wide - 14) / textWidth("#"))));
        }
      }
      const e = el(`cell ${x.kind}`, { left: X(c), top: Y(r), width: wide }, text);
      if (x.bg?.startsWith("#")) e.style.color = inkFor(x.bg);
      cells.push(e);
    }
  }
  const box = (id, x) => {
    const e = el("", { left: X(x.c0) - 1, top: Y(x.r0) - 1, width: colX(x.c1 + 1) - colX(x.c0) + 1, height: (x.r1 - x.r0 + 1) * ROW_H + 1 });
    e.id = id;
    return e;
  };
  const marks = S.anchor ? [box("range", sel)] : [];
  marks.push(box("cursor", { r0: S.cur.r, r1: S.cur.r, c0: S.cur.c, c1: S.cur.c }));
  const keep = editor ? [editor] : [];
  if (editor) {
    const { r, c } = editing;
    editor.style.left = `${X(c) - 1}px`;
    editor.style.top = `${Y(r) - 1}px`;
    editor.style.width = `${clamp(textWidth(editor.value) + 24, width(c) + 1, Math.max(width(c) + 1, w - X(c) - 4))}px`;
    editor.style.height = `${ROW_H + 1}px`;
  }
  // Replacing the focused editor would end the edit, so everything around it is replaced instead.
  for (const e of [...body.children]) if (e !== editor) e.remove();
  body.prepend(...back, ...lines, ...cells, ...marks);
  if (keep.length && !editor.isConnected) body.append(editor);
  $("cols").replaceChildren(...heads);
  $("rows").replaceChildren(...sides);
  drawFormula();
  drawStatus();
}

function drawFormula() {
  if (editor) return;
  const x = at(S.cur.r, S.cur.c);
  $("where").textContent = S.anchor ? rectName(selection()) : cellName(S.cur.r, S.cur.c);
  $("input").textContent = x?.input ?? "";
  $("preview").textContent = x?.note ?? (x && x.display !== x.input ? x.display : "");
  const spoken = `${cellName(S.cur.r, S.cur.c)} ${x?.display || "empty"}`;
  if ($("live").textContent !== spoken) $("live").textContent = spoken;
}

function mode() {
  if (editor) return "INSERT";
  if (document.activeElement === line) return "CONSOLE";
  if (S.anchor) return S.lineMode ? "V-LINE" : "VISUAL";
  return S.config.vim === "off" ? "READY" : "NORMAL";
}
let statsFor = "";
function drawStatus() {
  $("mode").textContent = `${mode()} ${S.count}${S.pending}`;
  $("message").textContent = S.message?.text ?? "";
  $("message").className = S.message?.bad ? "bad" : "";
  $("rates").textContent = S.rates ? `Rates ${S.rates}` : "No exchange rates yet";
  const sel = S.anchor ? rectName(selection()) : "";
  if (sel !== statsFor) {
    statsFor = sel;
    $("stats").textContent = "";
    if (sel) setTimeout(() => showStats(sel), 60);
  }
}
async function showStats(sel) {
  if (sel !== statsFor) return;
  const ask = (f) => invoke("peek", { tab: S.tab, text: `=${f}(${sel})` });
  const [n, sum, avg] = await Promise.all(["COUNT", "SUM", "AVERAGE"].map(ask));
  if (sel !== statsFor || n.text === "0") return;
  const part = (name, v) => (v.kind === "error" ? [] : [`${name} ${v.text}`]);
  $("stats").textContent = [...part("Sum", sum), ...part("Average", avg), `Count ${n.text}`].join("   ");
}

function drawTabs() {
  if ($("tabs").querySelector("input")) return;
  $("tabs").replaceChildren(...S.tabs.map((t) => {
    const b = document.createElement("button");
    b.textContent = t.name;
    b.setAttribute("role", "tab");
    b.setAttribute("aria-selected", t.id === S.tab);
    b.onclick = () => { finish(); goTab(t.id); grid.focus(); };
    b.ondblclick = () => renameTab(t);
    b.oncontextmenu = (e) => {
      e.preventDefault();
      e.stopPropagation();
      goTab(t.id);
      openMenu(e.clientX, e.clientY, [
        ["Rename", "", () => renameTab(t)],
        ["Move left", "", () => edit("move tab", { op: "move_tab", tab: t.id, by: -1 })],
        ["Move right", "", () => edit("move tab", { op: "move_tab", tab: t.id, by: 1 })],
        ["Delete", "", () => exec("tab delete")],
      ]);
    };
    if (t.id === S.tab) requestAnimationFrame(() => b.scrollIntoView({ block: "nearest", inline: "nearest" }));
    return b;
  }));
}
const goTab = (id) => id !== S.tab && task(() => pull(id, true));
function stepTab(by) {
  const i = S.tabs.findIndex((t) => t.id === S.tab), n = S.tabs.length;
  goTab(S.tabs[(i + by + n * 100) % n].id);
}
const newTab = () => { finish(); return exec("tab new"); };
function renameTab(t) {
  const b = $("tabs").children[S.tabs.findIndex((x) => x.id === t.id)];
  const i = document.createElement("input");
  i.value = t.name;
  b.replaceWith(i);
  i.select();
  let done = false;
  const end = (save) => {
    if (done) return;
    done = true;
    i.remove();
    drawTabs();
    if (save && i.value.trim() && i.value !== t.name) edit(`rename tab ${t.name}`, { op: "rename_tab", tab: t.id, name: i.value });
    grid.focus();
  };
  i.onblur = () => end(true);
  i.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === "Enter") end(true);
    if (e.key === "Escape") end(false);
  };
}

// ------------------------------------------------------------------ moving

function move(r, c, extend = false) {
  S.cur = { r: clamp(r, 0, MAX_ROW), c: clamp(c, 0, MAX_COL) };
  if (!extend) S.anchor = null;
  resize();
  const y = S.cur.r * ROW_H, x = colX(S.cur.c), w = width(S.cur.c);
  const h = grid.clientHeight - HEAD_H, vw = grid.clientWidth - HEAD_W;
  if (y < grid.scrollTop) grid.scrollTop = y;
  else if (y + ROW_H > grid.scrollTop + h) grid.scrollTop = y + ROW_H - h;
  if (x < grid.scrollLeft) grid.scrollLeft = x;
  else if (x + w > grid.scrollLeft + vw) grid.scrollLeft = Math.min(x, x + w - vw);
  draw();
}

/** The next cell where data starts or stops, as Ctrl+arrow does in other spreadsheets. */
function edge(r, c, dr, dc) {
  const full = (a, b) => !!at(a, b)?.input;
  const inside = (a, b) => a >= 0 && b >= 0 && a <= S.used.r + 1 && b <= S.used.c + 1;
  const end = () => (dr < 0 || dc < 0 ? { r: dr ? 0 : r, c: dc ? 0 : c } : { r: dr ? Math.max(r, S.used.r) : r, c: dc ? Math.max(c, S.used.c) : c });
  let a = r + dr, b = c + dc;
  if (!inside(a, b)) return end();
  if (full(r, c) && full(a, b)) {
    while (inside(a + dr, b + dc) && full(a + dr, b + dc)) { a += dr; b += dc; }
    return { r: a, c: b };
  }
  while (inside(a, b)) {
    if (full(a, b)) return { r: a, c: b };
    a += dr; b += dc;
  }
  return end();
}

function nextFilled(r, c, dir) {
  const row = S.byRow.get(r) ?? [];
  const hit = dir > 0 ? row.find((x) => x > c) : row.findLast((x) => x < c);
  if (hit !== undefined) return { r, c: hit };
  const rows = [...S.byRow.keys()].sort((a, b) => a - b);
  const nr = dir > 0 ? rows.find((x) => x > r) : rows.findLast((x) => x < r);
  if (nr === undefined) return { r, c };
  const list = S.byRow.get(nr);
  return { r: nr, c: dir > 0 ? list[0] : list.at(-1) };
}

const page = () => Math.max(1, Math.floor((grid.clientHeight - HEAD_H) / ROW_H / 2));

/** Where a movement key leads. `line` marks movements that act on whole rows after d or y. */
function motion(k, n, given) {
  let { r, c } = S.cur;
  const many = (f) => { let p = { r, c }; for (let i = 0; i < Math.min(n, 10000); i++) p = f(p); return p; };
  switch (k) {
    case "h": case "ArrowLeft": case "Backspace": return { r, c: c - n };
    case "l": case "ArrowRight": case " ": return { r, c: c + n };
    case "j": case "ArrowDown": return { r: r + n, c, line: true };
    case "k": case "ArrowUp": return { r: r - n, c, line: true };
    case "0": case "^": case "Home": return { r, c: 0 };
    case "$": case "End": return { r, c: (S.byRow.get(r) ?? [c]).at(-1), through: true };
    case "w": case "e": return many((p) => nextFilled(p.r, p.c, 1));
    case "b": return many((p) => nextFilled(p.r, p.c, -1));
    case "G": return { r: given ? n - 1 : S.used.r, c, line: true };
    case "gg": return { r: given ? n - 1 : 0, c, line: true };
    case "{": return { ...many((p) => edge(p.r, p.c, -1, 0)), line: true };
    case "}": return { ...many((p) => edge(p.r, p.c, 1, 0)), line: true };
    case "PageDown": return { r: r + page() * 2 * n, c, line: true };
    case "PageUp": return { r: r - page() * 2 * n, c, line: true };
  }
  return null;
}

// ------------------------------------------------------------------ editing a cell

let editor = null, editing = null, pointing = null;

function startEdit(text, caret = "end") {
  if (editor) return;
  S.anchor = null;
  const { r, c } = S.cur;
  editing = { r, c, tab: S.tab, before: at(r, c)?.input ?? "" };
  editor = document.createElement("input");
  editor.id = "editor";
  editor.spellcheck = false;
  editor.autocomplete = "off";
  editor.setAttribute("aria-label", `Edit ${cellName(r, c)}`);
  editor.value = text ?? editing.before;
  editor.oninput = () => { pointing = null; previewEdit(); draw(); };
  editor.onkeydown = editKeys;
  // Switching to another program keeps the edit open, for example to copy something into it.
  editor.onblur = () => { if (document.hasFocus()) finish(); };
  move(r, c);
  body.append(editor);
  editor.focus();
  const p = caret === "start" ? 0 : editor.value.length;
  editor.setSelectionRange(p, p);
  say("");
  previewEdit();
}

let previewId = 0;
/** Shows the result while typing. Plain words are not calculations, so they show nothing. */
async function previewInto(target, text, tab) {
  const id = ++previewId;
  if (!/[\d(:]/.test(text) || text.startsWith("'")) { target.textContent = ""; return; }
  const v = await invoke("peek", { tab, text });
  if (id === previewId) target.textContent = v.kind === "error" || v.kind === "range" || v.text === text.trim() ? "" : v.text;
}
function previewEdit() {
  $("where").textContent = cellName(editing.r, editing.c);
  $("input").textContent = editor.value;
  previewInto($("preview"), editor.value, editing.tab);
}

/** Saves the cell being edited, unless `cancel`. */
function finish(cancel = false) {
  if (!editor) return;
  const e = editor, { r, c, tab, before } = editing, input = e.value;
  editor = null;
  editing = pointing = null;
  previewId++;
  e.remove();
  if (!cancel && input !== before) {
    // Show the typed text at once; the result replaces it a moment later.
    const old = at(r, c);
    if (tab === S.tab) S.cells.set(key(r, c), { row: r, col: c, kind: "text", ...old, input, display: input });
    edit(`edit ${cellName(r, c)}`, { op: "set", tab, cells: [{ row: r, col: c, input }] });
    S.repeat = () => edit(`edit ${cellName(S.cur.r, S.cur.c)}`, { op: "set", tab: S.tab, cells: [{ ...rowcol(S.cur), input }] });
  }
  draw();
}
const rowcol = ({ r, c }) => ({ row: r, col: c });

function editKeys(e) {
  e.stopPropagation();
  if (e.isComposing) return;
  const { r, c } = editing;
  const leave = (a, b, cancel) => { e.preventDefault(); finish(cancel); move(a, b); grid.focus(); };
  // With vim keys, go on typing in the next cell until Escape.
  const next = (a, b) => { leave(a, b); if (S.config.vim !== "off") startEdit(); };
  if (e.key === "Enter") next(r + (e.shiftKey ? -1 : 1), c);
  else if (e.key === "Tab") next(r, c + (e.shiftKey ? -1 : 1));
  else if (e.key === "Escape" || (e.ctrlKey && e.key === "[")) leave(r, c, S.config.vim === "off");
  else if (e.ctrlKey && ["r", "p", "f", "g", "u"].includes(e.key)) e.preventDefault();
  else if (e.key === "F5") e.preventDefault();
}

/** While typing a formula, clicking a cell inserts its name. */
function pointAt(r, c, extend) {
  const v = editor.value, end = pointing ? pointing.end : editor.selectionStart;
  const start = pointing ? pointing.start : end;
  if (!pointing && !/[=+\-*/^(,;<>&]\s*$/.test(v.slice(0, start))) return false;
  const from = pointing && extend ? pointing.from : { r, c };
  const name = rectName({ r0: Math.min(from.r, r), c0: Math.min(from.c, c), r1: Math.max(from.r, r), c1: Math.max(from.c, c) });
  editor.value = v.slice(0, start) + name + v.slice(end);
  pointing = { start, end: start + name.length, from };
  editor.setSelectionRange(pointing.end, pointing.end);
  previewEdit();
  draw();
  return true;
}

// ------------------------------------------------------------------ clipboard

const copy = (rect, rows = false, plain = false) => task(async () => {
  await invoke("copy", { tab: S.tab, rect, rows, plain });
  const n = (rect.r1 - rect.r0 + 1) * (rect.c1 - rect.c0 + 1);
  say(plain ? "Copied numbers without units" : rows ? `Copied ${rect.r1 - rect.r0 + 1} row${rect.r1 > rect.r0 ? "s" : ""}` : n > 1 ? `Copied ${rectName(rect)}` : "Copied");
});

/** Splits tab-separated text, where quotes may hold tabs and line breaks. */
function readTsv(text) {
  const rows = [[]];
  let cell = "", i = 0;
  const t = text.replace(/\r\n?/g, "\n").replace(/\n$/, "");
  while (i <= t.length) {
    if (cell === "" && t[i] === '"') {
      const m = /^"((?:[^"]|"")*)"(?=[\t\n]|$)/.exec(t.slice(i));
      if (m) { cell = m[1].replaceAll('""', '"'); i += m[0].length; }
      else cell += t[i++];
      if (i < t.length && t[i] !== "\t" && t[i] !== "\n") continue;
    }
    if (i >= t.length || t[i] === "\t" || t[i] === "\n") {
      rows.at(-1).push({ input: cell });
      cell = "";
      if (t[i] === "\n") rows.push([]);
      i++;
    } else cell += t[i++];
  }
  return rows;
}

/** Cell colors from a table copied in another program, as rows of #rrggbb or null. */
function readColors(html) {
  if (!html.includes("<t")) return null;
  const doc = new DOMParser().parseFromString(html, "text/html");
  const table = doc.querySelector("table");
  if (!table || table.querySelector("[colspan]:not([colspan='1']), [rowspan]:not([rowspan='1'])")) return null;
  const ctx = document.createElement("canvas").getContext("2d");
  return [...table.rows].map((tr) => [...tr.cells].map((td) => {
    const color = td.style.backgroundColor || td.getAttribute("bgcolor");
    if (!color || color === "transparent" || color.startsWith("var")) return null;
    ctx.fillStyle = "#ffffff";
    ctx.fillStyle = color;
    return /^#(?!ffffff)/.test(ctx.fillStyle) ? ctx.fillStyle : null;
  }));
}

function paste({ before = false, times = 1 } = {}) {
  const sel = selection(), many = !!S.anchor;
  const go = () => task(async () => {
    const d = await invoke("read_clipboard");
    let cells, origin = null, rows = false;
    if (d.block) {
      ({ cells, rows } = d.block);
      origin = d.block.origin;
    } else {
      if (!d.text) return say("There is nothing to paste");
      cells = readTsv(d.text);
      const colors = readColors(d.html);
      if (colors?.length === cells.length) cells.forEach((row, r) => row.forEach((x, c) => (x.bg = colors[r][c] ?? null)));
    }
    // Copied rows make room for themselves, below the cursor or above it.
    const at0 = rows ? { row: many ? sel.r0 : S.cur.r + (before ? 0 : 1), col: 0 } : { row: sel.r0, col: sel.c0 };
    const cover = many && !rows ? [sel.r1 - sel.r0 + 1, sel.c1 - sel.c0 + 1] : null;
    const one = (row) => ({ op: "paste", tab: S.tab, row, col: at0.col, cells, origin, insert: rows, cover });
    const list = Array.from({ length: rows ? Math.min(times, 1000) : 1 }, (_, i) => one(at0.row + i * cells.length));
    await invoke("edit", { label: `paste at ${cellName(at0.row, at0.col)}`, edits: list });
    await pull();
    say("");
    const w = Math.max(...cells.map((x) => x.length)), h = cells.length;
    if (!rows && (w > 1 || h > 1)) {
      S.anchor = { r: at0.row + (cover?.[0] % h === 0 ? cover[0] : h) - 1, c: at0.col + (cover?.[1] % w === 0 ? cover[1] : w) - 1 };
      S.lineMode = false;
      // In vim, pasting leaves no selection behind.
      if (S.config.vim !== "off") S.anchor = null;
    }
    move(at0.row, rows ? S.cur.c : at0.col, !!S.anchor);
  });
  S.repeat = () => paste({ before, times });
  return go();
}

function clearCells(rect) {
  edit(`clear ${rectName(rect)}`, { op: "clear", tab: S.tab, rect });
}
function shiftCells(insert, rows, from, count) {
  const what = `${rows ? "row" : "col"} ${rows ? from + 1 : colName(from)}`;
  return edit(`${insert ? "insert" : "delete"} ${what}${count > 1 ? ` ${count}` : ""}`, { op: insert ? "insert" : "delete", tab: S.tab, rows, at: from, count });
}
function setColor(color) {
  const rect = selection();
  const go = (x) => edit(`color ${rectName(x)} ${color}`, { op: "color", tab: S.tab, rect: x, color });
  const h = rect.r1 - rect.r0, w = rect.c1 - rect.c0;
  S.repeat = () => go({ r0: S.cur.r, c0: S.cur.c, r1: S.cur.r + h, c1: S.cur.c + w });
  go(rect);
  S.anchor = null;
}

/** d, y and c, on a block of cells or on whole rows. */
function operate(op, rect, rows) {
  const again = { h: rect.r1 - rect.r0, w: rect.c1 - rect.c0 };
  if (op === "y") {
    copy(rows ? { ...rect, c0: 0, c1: S.used.c } : rect, rows);
  } else if (op === "d") {
    copy(rows ? { ...rect, c0: 0, c1: S.used.c } : rect, rows);
    if (rows) shiftCells(false, true, rect.r0, rect.r1 - rect.r0 + 1);
    else clearCells(rect);
    S.repeat = () => {
      const { r, c } = S.cur;
      operate("d", { r0: r, c0: rows ? 0 : c, r1: r + again.h, c1: rows ? 0 : c + again.w }, rows);
    };
  } else {
    if (rect.r0 !== rect.r1 || rect.c0 !== rect.c1) clearCells(rect);
    S.anchor = null;
    move(rect.r0, rect.c0);
    startEdit("");
    return;
  }
  S.anchor = null;
  move(rect.r0, rows ? S.cur.c : rect.c0);
}

function find(dir) {
  if (!S.search) return say("Nothing to search for yet. Use / first");
  const q = S.search.toLowerCase();
  const hits = [...S.cells.values()]
    .filter((x) => x.input && (x.input.toLowerCase().includes(q) || x.display.toLowerCase().includes(q)))
    .map((x) => key(x.row, x.col))
    .sort((a, b) => a - b);
  if (!hits.length) return say(`${S.search} was not found`, true);
  const here = key(S.cur.r, S.cur.c);
  const hit = dir > 0 ? hits.find((k) => k > here) ?? hits[0] : hits.findLast((k) => k < here) ?? hits.at(-1);
  say(`/${S.search}   ${hits.indexOf(hit) + 1} of ${hits.length}`);
  move(Math.floor(hit / 32768), hit % 32768);
}

// ------------------------------------------------------------------ keyboard

const MODIFIERS = ["Shift", "Control", "Alt", "Meta", "CapsLock", "AltGraph"];

function gridKeys(e) {
  if (e.isComposing || MODIFIERS.includes(e.key)) return;
  const k = e.key, ctrl = (e.ctrlKey || (MAC && e.metaKey && /^[acvxyz]$/i.test(e.key))) && !e.altKey;
  // Other keys with Command or the Windows key belong to the browser and the system.
  if (e.metaKey && !ctrl) return;
  const handled = ctrl ? ctrlKey(e, k) : e.altKey && !e.ctrlKey ? false : plainKey(e, k);
  if (handled) e.preventDefault();
  drawStatus();
}
grid.addEventListener("keydown", gridKeys);

function ctrlKey(e, k) {
  const n = +S.count || 1, sel = selection(), low = k.toLowerCase();
  S.count = S.pending = "";
  const arrows = { ArrowUp: [-1, 0], ArrowDown: [1, 0], ArrowLeft: [0, -1], ArrowRight: [0, 1] };
  if (arrows[k]) {
    const p = edge(S.cur.r, S.cur.c, ...arrows[k]);
    if (e.shiftKey && !S.anchor) { S.anchor = S.cur; S.lineMode = false; }
    move(p.r, p.c, e.shiftKey);
    return true;
  }
  switch (low) {
    case "c": copy(sel, !!S.anchor && S.lineMode, e.shiftKey); S.anchor = null; draw(); return true;
    case "x": operate("d", sel, false); return true;
    // A browser page gets the clipboard from the paste event that follows.
    case "v": if (web) return false; paste(); return true;
    case "z": exec(e.shiftKey ? "redo" : "undo"); return true;
    case "y": exec("redo"); return true;
    case "r": exec(`redo ${n}`); return true;
    case "a": S.anchor = { r: 0, c: 0 }; S.lineMode = false; move(S.used.r, S.used.c, true); return true;
    case "d": move(S.cur.r + page() * n, S.cur.c, !!S.anchor); return true;
    case "u": move(S.cur.r - page() * n, S.cur.c, !!S.anchor); return true;
    case "f": focusConsole("/"); return true;
    case "[": S.anchor = null; draw(); return true;
    case "home": move(0, 0, e.shiftKey && !!S.anchor); return true;
    case "end": move(S.used.r, S.used.c, e.shiftKey && !!S.anchor); return true;
  }
  return false;
}

function plainKey(e, k) {
  const vim = S.config.vim !== "off";
  // Selecting with Shift+arrows works in either mode.
  if (e.shiftKey && k.startsWith("Arrow")) {
    if (!S.anchor) { S.anchor = S.cur; S.lineMode = false; }
    const m = motion(k, +S.count || 1);
    S.count = "";
    move(m.r, m.c, true);
    return true;
  }
  if (!vim || k.length > 1) {
    const fixed = basicKey(e, k);
    if (fixed !== null) return fixed;
  }
  if (!vim) {
    if (k.length !== 1) return false;
    if (k === " " && S.anchor) return true;
    startEdit(k === " " ? "" : k);
    return true;
  }
  return vimKey(k);
}

/** Keys that mean the same with and without vim. Null when it is not one of them. */
function basicKey(e, k) {
  const sel = selection();
  switch (k) {
    case "Enter": case "F2":
      if (S.pending || (S.anchor && k === "Enter")) break;
      startEdit();
      return true;
    case "Tab": move(S.cur.r, S.cur.c + (e.shiftKey ? -1 : 1)); return true;
    case "Delete": clearCells(sel); S.anchor = null; S.repeat = () => clearCells(selection()); return true;
    case "Escape":
      S.count = S.pending = "";
      S.anchor = null;
      say("");
      draw();
      return true;
    case "Backspace":
      if (S.config.vim === "off") { clearCells(sel); return true; }
      break;
  }
  if (S.pending) return null;
  const m = k.length > 1 && motion(k, +S.count || 1, !!S.count);
  if (!m) return null;
  S.count = "";
  move(m.r, m.c, !!S.anchor);
  return true;
}

function vimKey(k) {
  if (/^[1-9]$/.test(k) || (k === "0" && S.count)) {
    if (S.count.length < 6) S.count += k;
    return true;
  }
  const given = !!S.count, n = +S.count || 1;
  const pending = S.pending;
  const reset = () => { S.count = S.pending = ""; };
  if (k.length > 1 && !motion(k, 1)) { reset(); return false; }

  // The second key of g-, z- and Z- commands.
  if (pending.endsWith("g") || pending === "Z") {
    const op = pending.slice(0, -1);
    if (pending === "Z") { reset(); if (k === "Z" || k === "Q") hide(); return true; }
    if (k === "g") return go(motion("gg", n, given), op);
    reset();
    if (k === "t") stepTab(1);
    else if (k === "T") stepTab(-1);
    else if (k === "c") colorMenu();
    return true;
  }
  if (k === "g") { S.pending += "g"; return true; }

  // The movement after d, y or c.
  if (pending) {
    if (k === pending) {
      reset();
      const { r, c } = S.cur;
      if (k === "c") operate("c", { r0: r, c0: c, r1: r, c1: c }, false);
      else operate(k, { r0: r, c0: 0, r1: Math.min(MAX_ROW, r + n - 1), c1: 0 }, true);
      return true;
    }
    return go(motion(k, n, given), pending);
  }
  const m = motion(k, n, given);
  if (m) return go(m, "");

  reset();
  const { r, c } = S.cur, sel = selection(), one = { r0: r, c0: c, r1: r, c1: c };
  if (S.anchor) {
    const rows = S.lineMode;
    switch (k) {
      case "d": case "x": case "y": case "c": case "s": operate({ x: "d", s: "c" }[k] ?? k, sel, rows && k !== "c" && k !== "s"); return true;
      case "D": case "X": case "Y": operate(k === "Y" ? "y" : "d", sel, true); return true;
      case "v": case "V": {
        const want = k === "V";
        if (S.lineMode === want) S.anchor = null; else S.lineMode = want;
        draw();
        return true;
      }
      case "o": [S.anchor, S.cur] = [S.cur, S.anchor]; move(S.cur.r, S.cur.c, true); return true;
      case "p": case "P": paste(); return true;
      case ":": focusConsole(`${rectName(sel)} `, 0); return true;
    }
  }
  switch (k) {
    case "i": case "I": startEdit(undefined, "start"); break;
    case "a": case "A": startEdit(); break;
    case "s": case "C": operate("c", one, false); break;
    case "=": startEdit("="); break;
    case "x": operate("d", { ...one, c1: Math.min(MAX_COL, c + n - 1) }, false); break;
    case "D": operate("d", { ...one, c1: Math.max(c, motion("$", 1).c) }, false); break;
    case "Y": operate("y", { ...one, r1: r + n - 1 }, true); break;
    case "d": case "y": case "c": S.pending = k; if (given) S.count = String(n); break;
    case "Z": S.pending = "Z"; break;
    case "p": paste({ times: n }); break;
    case "P": paste({ before: true, times: n }); break;
    case "u": exec(`undo ${n}`); break;
    case "o": case "O": {
      const to = k === "o" ? r + 1 : r;
      shiftCells(true, true, to, 1).then(() => { move(to, c); startEdit(""); });
      break;
    }
    case "v": case "V": S.anchor = { ...S.cur }; S.lineMode = k === "V"; draw(); break;
    case ".": if (S.repeat) for (let i = 0; i < Math.min(n, 1000); i++) S.repeat(); break;
    case "/": focusConsole("/"); break;
    case "n": find(1); break;
    case "N": find(-1); break;
    case ":": focusConsole(); break;
    case ">": case "<": setWidth(c, width(c) + (k === ">" ? 15 : -15) * n); break;
    case "?": showHelp(); break;
    default: return false;
  }
  return true;
}

/** Moves, or applies a waiting d, y or c up to where the movement leads. */
function go(m, op) {
  S.count = S.pending = "";
  if (!m) return true;
  const { r, c } = S.cur, tr = clamp(m.r, 0, MAX_ROW), tc = clamp(m.c, 0, MAX_COL);
  if (!op) { move(tr, tc, !!S.anchor); return true; }
  if (m.line) {
    const rect = { r0: Math.min(r, tr), r1: Math.max(r, tr), c0: 0, c1: 0 };
    if (op === "c") operate("c", { ...rect, c0: c, c1: c }, false);
    else operate(op, rect, true);
  } else if (tr === r) {
    // Like vim, the target itself is left out, except for $.
    const [a, b] = tc < c ? [tc, c - 1] : [c, m.through ? tc : Math.max(c, tc - 1)];
    if (tc !== c || m.through) operate(op, { r0: r, r1: r, c0: a, c1: b }, false);
  } else {
    // w and b may reach another row; stay on this one.
    const end = tr > r ? Math.max(c, motion("$", 1).c) : c - 1;
    if (tr > r || c > 0) operate(op, { r0: r, r1: r, c0: tr > r ? c : 0, c1: end }, false);
  }
  return true;
}

document.addEventListener("keydown", (e) => {
  if (e.isComposing) return;
  const ctrl = e.ctrlKey && !e.altKey;
  let done = true;
  if (!$("sheet-help").hidden) {
    if (e.key === "Escape" || e.key === "F1" || e.key === "q" || e.key === "?") hideHelp(); else done = false;
  } else if (e.key === "F1") showHelp();
  else if (ctrl && e.code === "Backquote") { if (e.shiftKey) moveConsole(); else toggleConsole(); }
  else if (ctrl && e.key === "t") newTab();
  // While the console suggests something, Ctrl+N chooses the next one.
  else if (ctrl && e.key === "n" && !(e.target === line && offers.length)) newTab();
  else if (ctrl && (e.key === "PageDown" || (e.key === "Tab" && !e.shiftKey))) { finish(); stepTab(1); }
  else if (ctrl && (e.key === "PageUp" || e.key === "Tab")) { finish(); stepTab(-1); }
  else if (ctrl && e.key === "w") hide();
  // Browsers keep Ctrl+T, Ctrl+N and Ctrl+Tab for themselves.
  else if (web && e.altKey && !e.ctrlKey && e.code === "KeyT") newTab();
  else if (web && (e.key === "F5" || (ctrl && /^[+\-=0]$/.test(e.key)))) done = false;
  // Stop browser shortcuts such as reload and print from reaching the page.
  else if (e.key === "F5" || e.key === "F3" || e.key === "F7" || (ctrl && /^[rpfgjhuso+\-=0]$/i.test(e.key))) done = e.target !== line || !"u".includes(e.key);
  else done = false;
  if (done) e.preventDefault();
  // When nothing has the focus, keys belong to the grid.
  else if (e.target === document.body && !editor) { grid.focus(); gridKeys(e); }
}, true);

// ------------------------------------------------------------------ mouse

function hit(e) {
  const b = sheet.getBoundingClientRect(), x = e.clientX - b.left, y = e.clientY - b.top;
  const sx = x - HEAD_W + grid.scrollLeft;
  const c = colAt(Math.max(0, sx));
  const near = x > HEAD_W && y < HEAD_H ? [c, c - 1].find((k) => k >= 0 && Math.abs(colX(k + 1) - sx) < 5) : undefined;
  return {
    r: clamp(Math.floor((y - HEAD_H + grid.scrollTop) / ROW_H), 0, MAX_ROW),
    c, head: y < HEAD_H, side: x < HEAD_W, edge: near,
    bar: x >= grid.clientWidth || y >= grid.clientHeight,
  };
}
let drag = null;
grid.addEventListener("mousedown", (e) => {
  if (e.target === editor) return;
  const p = hit(e);
  if (p.bar) return;
  if (editor && !p.head && !p.side && e.button === 0 && pointAt(p.r, p.c, e.shiftKey)) {
    drag = "point";
    e.preventDefault();
    return;
  }
  finish();
  grid.focus();
  if (e.button === 2) {
    const s = selection();
    if (!(p.r >= s.r0 && p.r <= s.r1 && p.c >= s.c0 && p.c <= s.c1)) move(p.r, p.c);
    return;
  }
  if (e.button !== 0) return;
  e.preventDefault();
  if (p.edge !== undefined) drag = { col: p.edge, x: e.clientX, w: width(p.edge), old: S.widths[p.edge] };
  else if (p.head) { S.anchor = { r: Math.max(S.used.r, 0), c: p.c }; S.lineMode = false; drag = "cols"; move(0, p.c, true); }
  else if (p.side) { S.anchor = { r: p.r, c: S.cur.c }; S.lineMode = true; drag = "cells"; move(p.r, S.cur.c, true); }
  else {
    if (e.shiftKey) S.anchor ??= { ...S.cur };
    drag = "cells";
    drag0 = e.shiftKey ? null : p;
    if (!e.shiftKey) S.lineMode = false;
    move(p.r, p.c, e.shiftKey);
  }
});
let drag0 = null;
window.addEventListener("mousemove", (e) => {
  if (!drag) {
    if (e.target === grid || sheet.contains(e.target)) grid.style.cursor = hit(e).edge !== undefined ? "col-resize" : "";
    return;
  }
  const p = hit(e);
  if (drag === "point") pointAt(p.r, p.c, true);
  else if (drag.col !== undefined) { S.widths[drag.col] = clamp(drag.w + e.clientX - drag.x, 24, 1200); resize(); draw(); }
  else if (drag === "cols") move(0, p.c, true);
  else if (p.r !== S.cur.r || p.c !== S.cur.c) {
    if (drag0 && !S.anchor) S.anchor = { r: drag0.r, c: drag0.c };
    move(p.r, p.c, true);
  }
});
window.addEventListener("mouseup", () => {
  if (drag?.col !== undefined && S.widths[drag.col] !== drag.w) {
    const w = S.widths[drag.col];
    if (w !== undefined) setWidth(drag.col, w);
  }
  if (drag === "point") editor?.focus();
  drag = drag0 = null;
});
grid.addEventListener("dblclick", (e) => {
  const p = hit(e);
  if (p.edge !== undefined) fitWidth(p.edge);
  else if (!p.head && !p.side && !p.bar && e.target !== editor) startEdit();
});
grid.addEventListener("scroll", draw);
new ResizeObserver(() => { resize(); draw(); }).observe(grid);

const setWidth = (col, w) => edit(`width ${colName(col)}`, { op: "width", tab: S.tab, col, width: w });
function fitWidth(col) {
  let w = 0;
  for (const x of S.cells.values()) if (x.col === col && x.input) w = Math.max(w, textWidth(x.display) + 17);
  setWidth(col, w ? Math.max(40, w) : null);
}

document.addEventListener("contextmenu", (e) => {
  if (e.target === line || e.target === editor || $("log").contains(e.target) || e.target.closest("dialog")) return;
  e.preventDefault();
  if (!grid.contains(e.target)) return;
  const s = selection(), rows = s.r1 - s.r0 + 1, cols = s.c1 - s.c0 + 1;
  const many = (n, w) => (n === 1 ? w : `${n} ${w}s`);
  openMenu(e.clientX, e.clientY, [
    "colors",
    ["Copy", "Ctrl+C", () => copy(s)],
    ["Copy numbers without units", "Ctrl+Shift+C", () => copy(s, false, true)],
    ["Paste", "Ctrl+V", () => paste()],
    ["Clear", "Del", () => clearCells(s)],
    [`Insert ${many(rows, "row")} above`, "", () => shiftCells(true, true, s.r0, rows)],
    [`Insert ${many(cols, "column")} left`, "", () => shiftCells(true, false, s.c0, cols)],
    [`Delete ${many(rows, "row")}`, "", () => shiftCells(false, true, s.r0, rows)],
    [`Delete ${many(cols, "column")}`, "", () => shiftCells(false, false, s.c0, cols)],
  ]);
});

// ------------------------------------------------------------------ menus

const menu = $("menu");
function openMenu(x, y, items) {
  menu.replaceChildren(...items.map((i) => (i === "colors" ? swatches() : menuItem(...i))));
  menu.hidden = false;
  menu.style.left = `${Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, innerHeight - menu.offsetHeight - 4))}px`;
  menu.querySelector("button").focus();
}
function closeMenu() {
  if (menu.hidden) return;
  menu.hidden = true;
  grid.focus();
}
function menuItem(name, hint, run) {
  const b = document.createElement("button"), s = document.createElement("span");
  b.setAttribute("role", "menuitem");
  b.textContent = name;
  s.textContent = hint;
  b.append(s);
  b.onclick = () => { closeMenu(); run(); };
  return b;
}
function swatches() {
  const box = document.createElement("div"), wrap = document.createElement("div");
  box.id = "swatches";
  [...COLORS, "none"].forEach((c, i) => {
    const b = document.createElement("button");
    b.className = "swatch";
    b.style.background = c === "none" ? "" : `var(--${c})`;
    b.textContent = (i + 1) % 10;
    b.title = c === "none" ? "No color" : c;
    b.setAttribute("aria-label", b.title);
    b.dataset.key = (i + 1) % 10;
    b.onclick = () => { closeMenu(); setColor(c); };
    box.append(b);
  });
  const l = document.createElement("label"), i = document.createElement("input");
  l.textContent = "Custom";
  i.type = "color";
  i.value = "#ffcc66";
  i.onchange = () => { closeMenu(); setColor(i.value); };
  l.append(i);
  wrap.append(box, l);
  return wrap;
}
function colorMenu() {
  const b = sheet.getBoundingClientRect(), s = selection();
  openMenu(b.left + HEAD_W + colX(s.c0) - grid.scrollLeft, b.top + HEAD_H + (s.r1 + 1) * ROW_H - grid.scrollTop + 4, ["colors"]);
}
menu.addEventListener("keydown", (e) => {
  const all = [...menu.querySelectorAll("button")], i = all.indexOf(document.activeElement);
  const inColors = document.activeElement?.classList.contains("swatch");
  const step = { ArrowDown: inColors ? 5 : 1, j: inColors ? 5 : 1, ArrowUp: inColors ? -5 : -1, k: inColors ? -5 : -1, ArrowRight: 1, l: 1, ArrowLeft: -1, h: -1 }[e.key];
  const color = menu.querySelector(`[data-key="${e.key}"]`);
  if (e.key === "Escape") closeMenu();
  else if (step) all[clamp(i + step, 0, all.length - 1)].focus();
  else if (color) color.click();
  else return;
  e.preventDefault();
  e.stopPropagation();
});
window.addEventListener("mousedown", (e) => { if (!menu.contains(e.target)) menu.hidden = true; }, true);
window.addEventListener("blur", () => { menu.hidden = true; });

// ------------------------------------------------------------------ console

const line = $("line"), log = $("log"), panel = $("console");
let recall = -1, draft = "";

// Beside the grid the input is at the top, with the newest line first. Below it, both are at the bottom.
const showNewest = () => { log.scrollTop = sideways() ? 0 : log.scrollHeight; };
const atNewest = () => (sideways() ? log.scrollTop : log.scrollHeight - log.scrollTop - log.clientHeight) < 40;
function drawConsole(lines) {
  const last = S.console.at(-1)?.id, now = lines.at(-1)?.id;
  if (last === now && S.console.length === lines.length) return;
  S.console = lines;
  const follow = atNewest() || now !== last;
  drawLog();
  if (follow) showNewest();
}
function drawLog() {
  const entries = S.console.map((x) => {
    const long = x.output.includes("\n") || x.output.length > 90;
    const e = el(`entry${long ? " long" : ""}${x.ok ? "" : " bad"}`, {});
    const left = document.createElement("span"), who = document.createElement("span"), out = document.createElement("div");
    left.className = "in";
    who.className = "who";
    who.textContent = `${x.source} > `;
    left.append(who, x.input);
    out.className = "out";
    out.textContent = x.output;
    e.append(left, out);
    return e;
  });
  log.replaceChildren(...(sideways() ? entries.reverse() : entries));
}

function toggleConsole(show = panel.hidden) {
  panel.hidden = !show;
  localStorage.setItem(CONSOLE_KEY, show ? "on" : "off");
  if (show) focusConsole(); else grid.focus();
}
function focusConsole(text = "", caret) {
  finish();
  menu.hidden = true;
  panel.hidden = false;
  showNewest();
  if (text) line.value = text;
  line.focus();
  const p = caret ?? line.value.length;
  line.setSelectionRange(p, p);
  recall = -1;
  drawStatus();
}

// Suggestions. Tab takes the first one, or the one chosen with the arrow keys; Enter runs the line
// as typed unless one was chosen.
const list = $("complete");
let offers = [], chosen = -1, offered = Promise.resolve(), offerId = 0;
function suggest() {
  const id = ++offerId, caret = line.selectionStart, v = line.value;
  // Nothing is suggested in the middle of a word.
  if (!v || caret !== line.selectionEnd || /^\w/.test(v.slice(caret))) { hideOffers(); return; }
  offered = invoke("complete", { tab: S.tab, before: v.slice(0, caret) }).then((found) => {
    if (id !== offerId) return;
    // Whole lines used before only fit at the end.
    offers = caret < v.length ? found.filter((o) => o.hint !== "used before") : found;
    chosen = -1;
    drawOffers();
  });
}
function hideOffers() {
  offerId++;
  offers = [];
  chosen = -1;
  drawOffers();
}
function drawOffers() {
  list.hidden = !offers.length;
  line.setAttribute("aria-expanded", !!offers.length);
  if (chosen < 0) line.removeAttribute("aria-activedescendant");
  else line.setAttribute("aria-activedescendant", `offer-${chosen}`);
  list.replaceChildren(...offers.map((o, i) => {
    const e = el(i === chosen ? "on" : "", {}), a = document.createElement("span"), b = document.createElement("span");
    e.id = `offer-${i}`;
    e.setAttribute("role", "option");
    e.setAttribute("aria-selected", i === chosen);
    a.textContent = o.text;
    b.textContent = o.hint;
    e.append(a, b);
    // Keeps the focus in the console.
    e.onmousedown = (m) => { m.preventDefault(); take(i); };
    return e;
  }));
}
function take(i) {
  const o = offers[i];
  if (!o) return;
  const p = line.selectionStart;
  line.setRangeText(o.text, p - o.replace, p, "end");
  typed();
}
line.addEventListener("blur", hideOffers);

line.addEventListener("input", typed);
function typed() {
  suggest();
  recall = -1;
  const t = line.value;
  // Only calculations have an answer to preview, not commands.
  if (/^\s*ai\s/i.test(t) || /^\s*(\/|[a-z]+\s+\S)/i.test(t) && !/^\s*[a-z]+\s*[-+*/^(]/i.test(t)) { previewId++; $("answer").textContent = ""; }
  else previewInto($("answer"), t, S.tab);
}
line.addEventListener("keydown", (e) => {
  e.stopPropagation();
  if (e.isComposing) return;
  const past = S.console.filter((x) => x.source === "you").map((x) => x.input);
  const step = { ArrowDown: 1, ArrowUp: -1 }[e.key] ?? (e.ctrlKey ? { n: 1, p: -1 }[e.key] : undefined);
  if (e.key === "Tab" && !e.shiftKey && line.value) {
    offered.then(() => take(Math.max(chosen, 0)));
  } else if (step && offers.length) {
    // One step past either end goes back to choosing nothing.
    const n = offers.length + 1;
    chosen = ((chosen + 1 + step + n) % n) - 1;
    drawOffers();
  } else if (e.key === "Enter" && chosen >= 0) {
    take(chosen);
  } else if (e.key === "Escape" && offers.length) {
    hideOffers();
  } else if (e.key === "Enter") {
    hideOffers();
    const text = line.value.trim();
    line.value = "";
    $("answer").textContent = "";
    previewId++;
    recall = -1;
    if (!text) return grid.focus();
    if (text.startsWith("/")) { S.search = text.slice(1); grid.focus(); return find(1); }
    const command = text.replace(/^:+/, "");
    if (/^(q|quit|wq|x)!?$/.test(command)) { hide(); return grid.focus(); }
    if (/^w!?$/.test(command)) return say("Everything is saved automatically");
    if (/^ai(\s|$)/i.test(command)) return askAi(command);
    if (web && /^(export|import)$/i.test(command)) return file(command.toLowerCase());
    // Commands that move the cursor put you back in the grid to use it.
    exec(command, true).then((r) => { if (r?.select && /^(goto|find)/i.test(command)) grid.focus(); });
  } else if (e.ctrlKey && e.key === "c" && aiTimer && line.selectionStart === line.selectionEnd) {
    askAi("ai stop");
  } else if (e.key === "Escape" || (e.ctrlKey && e.key === "[")) {
    grid.focus();
  } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
    if (recall < 0) draft = line.value;
    recall = clamp(recall + (e.key === "ArrowUp" ? 1 : -1), -1, past.length - 1);
    line.value = recall < 0 ? draft : past.at(-1 - recall);
    previewId++;
    $("answer").textContent = "";
  } else return;
  e.preventDefault();
});
$("prompt").onclick = () => line.focus();
/** Puts the console below or beside the grid. Each place has its own size. */
const sideways = () => $("split").classList.contains("side");
const moveLabel = () => (sideways() ? "Move console below the grid" : "Move console to the right");
function placeConsole() {
  const side = S.config.console === "right";
  if (side === sideways() && panel.dataset.placed) return;
  panel.dataset.placed = "yes";
  $("split").classList.toggle("side", side);
  $("move-console").title = `${moveLabel()} (Ctrl+Shift+\`)`;
  $("move-console").setAttribute("aria-label", moveLabel());
  const size = +localStorage.getItem(side ? WIDTH_KEY : HEIGHT_KEY);
  panel.style.width = side && size ? `${size}px` : "";
  panel.style.height = !side && size ? `${size}px` : "";
  drawLog();
  showNewest();
}
const moveConsole = () => exec(`config console ${sideways() ? "bottom" : "right"}`).then(() => { if (panel.hidden) toggleConsole(true); });
$("toggle-console").oncontextmenu = $("sizer").oncontextmenu = (e) => {
  e.preventDefault();
  e.stopPropagation();
  openMenu(e.clientX, e.clientY, [[moveLabel(), "Ctrl+Shift+`", moveConsole]]);
};
$("console-head").onmousedown = (e) => e.preventDefault(); // typing carries on where it was
$("move-console").onclick = moveConsole;
$("close-console").onclick = () => toggleConsole(false);
$("sizer").onmousedown = (e) => {
  e.preventDefault();
  if (e.button) return;
  const side = sideways(), x = e.clientX, y = e.clientY, w = panel.offsetWidth, h = panel.offsetHeight;
  const on = (m) => {
    const follow = atNewest();
    if (side) panel.style.width = `${clamp(w + x - m.clientX, 200, Math.max(200, innerWidth - 180))}px`;
    else panel.style.height = `${clamp(h + y - m.clientY, 70, Math.max(70, innerHeight - 200))}px`;
    if (follow) showNewest();
  };
  const off = () => {
    window.removeEventListener("mousemove", on);
    window.removeEventListener("mouseup", off);
    localStorage.setItem(side ? WIDTH_KEY : HEIGHT_KEY, side ? panel.offsetWidth : panel.offsetHeight);
  };
  window.addEventListener("mousemove", on);
  window.addEventListener("mouseup", off);
};
document.addEventListener("focusin", drawStatus);
document.addEventListener("focusout", drawStatus);

// ------------------------------------------------------------------ help

const HELP = [
  ["Moving", [["h j k l", "left, down, up, right (or arrows)"], ["w b", "next or previous filled cell"], ["0 $", "start or end of the row"], ["gg G 12G", "top, bottom, row 12"], ["{ } Ctrl+arrow", "edge of the data"], ["Ctrl+D Ctrl+U", "half a page down or up"], ["gt gT", "next or previous tab"], ["/ n N", "search, next, previous"]]],
  ["Editing", [["i a Enter", "edit the cell"], ["s cc", "replace the cell"], ["=", "start a formula; click cells to add them"], ["Enter Tab", "save and type in the cell below or to the right"], ["Esc", "save and stop typing"], ["x dd", "cut the cell, cut the row"], ["yy p P", "copy the row, paste below or above"], ["v V", "select cells or rows, then d y c p"], ["o O", "new row below or above"], ["u Ctrl+R .", "undo, redo, repeat"], ["gc", "cell color"], ["< >", "narrower or wider column"]]],
  ["App", [[":", "go to the console"], ["Esc", "back to the grid"], ["ai ...", "in the console: ask Claude to change the sheet"], ["Tab", "in the console: complete what you are typing"], ["Ctrl+`", "show or hide the console"], ["Ctrl+Shift+`", "console below or beside the grid"], ["Ctrl+N Ctrl+T", "new tab (right-click a tab for more)"], ["Ctrl+C Ctrl+V", "copy and paste, also with other apps"], ["Ctrl+Shift+C", "copy numbers without units"], [":q ZZ", "hide the window"]]],
];
function showHelp() {
  finish();
  const box = $("help-box"), two = el("two", {});
  const section = (title, rows) => {
    const s = document.createElement("section"), h = document.createElement("h2"), dl = document.createElement("dl");
    h.textContent = title;
    for (const [a, b] of rows) {
      const dt = document.createElement("dt"), dd = document.createElement("dd");
      dt.textContent = a;
      dd.textContent = b;
      dl.append(dt, dd);
    }
    s.append(h, dl);
    return s;
  };
  const open = (S.config.hotkey ?? "off") === "off" ? [] : [[S.config.hotkey, "open Quick Calc from anywhere"]];
  const own = { "Ctrl+N Ctrl+T": "Alt+T", ":q ZZ": null };
  const app = HELP[2][1].filter(([k]) => !web || own[k] !== null).map(([k, t]) => [(web && own[k]) || k, web ? t.replace("ask Claude", "ask the AI") : t]);
  const examples = [["5 USD to AUD", "currency"], ["5 kj to cal", "units (cal is food calories)"], ["12 Mar 2027 + 4 days", "dates"], ["=SUM(A1:A5)", "formulas"], ["=JS(\"a * 2\", A1)", "JavaScript"], ["'5+3", "keep as text"], ["help", "in the console: every command"]];
  two.append(...HELP.map(([t, rows]) => section(t, t === "App" ? [...open, ...app] : rows)), section("Type in a cell or the console", examples));
  box.replaceChildren(two);
  if (web) {
    const about = el("about", {}), link = document.createElement("a");
    link.textContent = "Exchange Rate API";
    link.href = "https://www.exchangerate-api.com";
    link.target = "_blank";
    link.rel = "noopener";
    about.append("Your sheets are kept in this browser only. Clearing its site data deletes them, so save a copy now and then (File). Exchange rates by ", link, ".");
    box.append(about);
  }
  $("sheet-help").hidden = false;
  box.focus();
}
function hideHelp() {
  $("sheet-help").hidden = true;
  grid.focus();
}
$("sheet-help").onmousedown = (e) => { if (e.target === $("sheet-help")) hideHelp(); };

// ------------------------------------------------------------------ start

$("new-tab").onclick = () => { newTab(); grid.focus(); };
$("help").onclick = showHelp;
if (web) {
  $("file").hidden = false;
  $("new-tab").title = "New tab (Alt+T)";
  $("file").onclick = () => {
    finish();
    const b = $("file").getBoundingClientRect(), vim = S.config.vim !== "off";
    openMenu(b.left, b.bottom + 4, [
      ["Save a copy", "export", () => file("export")],
      ["Open a copy", "import", () => file("import")],
      ["Choose an AI", "ai setup", () => web.setup()],
      [`Turn vim keys ${vim ? "off" : "on"}`, "", () => exec(`config vim ${vim ? "off" : "on"}`)],
    ]);
  };
  document.addEventListener("paste", (e) => {
    if (e.target.closest?.("input, dialog")) return;
    e.preventDefault();
    web.offer(e.clipboardData);
    paste();
  });
  addEventListener("beforeunload", (e) => { if (editor && editor.value !== (at(editing.r, editing.c)?.input ?? "")) e.preventDefault(); });
}
$("toggle-console").onclick = () => toggleConsole();
$("color").onclick = () => { finish(); const b = $("color").getBoundingClientRect(); openMenu(b.left, b.bottom + 4, ["colors"]); };
$("formula").onclick = () => { if (!editor) startEdit(); };

const catchUp = () => task(() => pull());
listen("changed", catchUp);
listen("shown", () => { catchUp(); if (document.activeElement === document.body) grid.focus(); });
listen("console", () => focusConsole());

if (localStorage.getItem(CONSOLE_KEY) === "off") panel.hidden = true;
pull(null, true).then(async () => {
  grid.focus();
  // Timers still run in a hidden window, while animation frames may not.
  paint();
  const ms = await invoke("ready");
  S.ready = true;
  console.info(`ready in ${ms} ms`);
  if (web && !S.cells.size && !S.console.length) say(S.config.vim === "off" ? "Type 5 USD to AUD in a cell, or press F1 for help" : "Press i to type in a cell, or F1 for help. No vim? Turn it off under File");
}).catch((e) => { say(String(e), true); invoke("ready"); });
