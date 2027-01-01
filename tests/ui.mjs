// Drives the real app window through WebView2's debugging port, on a temporary workbook.
// Run with: node tests/ui.mjs [path to quick-calc.exe]   (build it and qcalc first)
// Quit Quick Calc before running it, because only one copy can be open.
import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname, resolve } from "node:path";

const exe = resolve(process.argv[2] ?? "target/debug/quick-calc.exe");
const shots = process.env.SHOTS;
const dir = mkdtempSync(join(tmpdir(), "qcalc-ui-"));
const PORT = 9333;
const env = {
  ...process.env, QCALC_DB: join(dir, "t.db"), QCALC_DATE_FORMAT: "d/MM/yyyy", WEBVIEW2_USER_DATA_FOLDER: join(dir, "web"),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
};
env.QCALC_CLAUDE = join(dir, "claude.cmd");
writeFileSync(env.QCALC_CLAUDE, `@"${process.execPath}" "${join(import.meta.dirname, "fake-claude.mjs")}" %*\r\n`);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const cli = (...a) => execFileSync(join(dirname(exe), "qcalc.exe"), a, { env, encoding: "utf8" }).trim();
const ps = (c) => execFileSync("powershell", ["-NoProfile", "-Command", c], { encoding: "utf8" });

const app = spawn(exe, [], { env, stdio: "ignore" });
let ws, id = 0, passed = 0;
const waiting = new Map(), problems = [], failed = [];

async function connect() {
  for (let i = 0; i < 100; i++) {
    try {
      const page = (await (await fetch(`http://127.0.0.1:${PORT}/json`)).json()).find((p) => p.type === "page");
      if (page) {
        ws = new WebSocket(page.webSocketDebuggerUrl);
        await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
        ws.onmessage = (m) => {
          const d = JSON.parse(m.data);
          if (d.id) waiting.get(d.id)?.(d);
          if (d.method === "Runtime.exceptionThrown") problems.push(d.params.exceptionDetails.exception?.description ?? "exception");
          if (d.method === "Log.entryAdded") console.log("  log:", d.params.entry.text.slice(0, 300));
          if (d.method === "Runtime.consoleAPICalled") {
            const text = d.params.args.map((a) => a.value).join(" ");
            if (d.params.type === "error") problems.push(text); else console.log("  page:", text);
          }
        };
        return;
      }
    } catch { /* not up yet */ }
    await sleep(100);
  }
  throw new Error("The app did not start");
}
const send = (method, params = {}) => new Promise((ok) => {
  ws.send(JSON.stringify({ id: ++id, method, params }));
  waiting.set(id, (d) => { waiting.delete(d.id); ok(d.result ?? d); });
});
async function js(expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? "script failed");
  return r.result.value;
}
const settle = async () => { await js("queue"); await sleep(25); await js("queue"); };

const CODES = { Escape: 27, Enter: 13, Tab: 9, Delete: 46, ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, F1: 112, F2: 113 };
async function key(k, { ctrl = false, shift = false } = {}) {
  const code = CODES[k] ?? (/[a-z0-9]/i.test(k) ? k.toUpperCase().charCodeAt(0) : 0);
  const text = k.length === 1 && !ctrl ? k : k === "Enter" ? "\r" : undefined;
  const p = { key: k, windowsVirtualKeyCode: code, modifiers: (ctrl ? 2 : 0) + (shift ? 8 : 0), text };
  await send("Input.dispatchKeyEvent", { type: text ? "keyDown" : "rawKeyDown", ...p });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...p, text: undefined });
}
/** Presses keys one by one: "3jdd", with names such as <Esc> and <C-v>. */
async function keys(s) {
  for (const [, name, ch] of s.matchAll(/<([^>]+)>|(.)/gs)) {
    if (ch) await key(ch);
    else if (name === "lt") await key("<");
    else if (/^C-/.test(name)) await key(name.slice(2), { ctrl: true });
    else if (/^S-/.test(name)) await key(name.slice(2), { shift: true });
    else await key({ Esc: "Escape", CR: "Enter", Up: "ArrowUp", Down: "ArrowDown", Left: "ArrowLeft", Right: "ArrowRight", Del: "Delete" }[name] ?? name);
  }
  await settle();
}
async function type(s) { await send("Input.insertText", { text: s }); }
async function enter(s) { await keys("s"); await type(s); await keys("<CR><Esc>"); }
async function command(s) { await keys(":"); await type(s); await keys("<CR>"); await keys("<Esc>"); }
async function mouse(type, x, y, o = {}) { await send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: 1, clickCount: 1, ...o }); }
const spot = (r, c) => js(`(() => { const b = sheet.getBoundingClientRect(); return [b.left + HEAD_W + colX(${c}) - grid.scrollLeft + 20, b.top + HEAD_H + ${r} * ROW_H - grid.scrollTop + 10]; })()`);
async function click(r, c, o) { const [x, y] = await spot(r, c); await mouse("mousePressed", x, y, o); await mouse("mouseReleased", x, y, o); await settle(); }
async function dragTo(a, b) { const p = await spot(...a), q = await spot(...b); await mouse("mousePressed", ...p); await mouse("mouseMoved", ...q); await mouse("mouseReleased", ...q); await settle(); }
const shown = (name) => js(`(() => { const t = [...S.cells.values()].find(x => cellName(x.row, x.col) === "${name}"); return t?.display ?? ""; })()`);
const cursor = () => js("cellName(S.cur.r, S.cur.c)");
async function shot(name) {
  if (!shots) return;
  mkdirSync(shots, { recursive: true });
  const r = await send("Page.captureScreenshot", { format: "png" });
  writeFileSync(join(shots, `${name}.png`), Buffer.from(r.data, "base64"));
}
function is(got, want, what) {
  if (JSON.stringify(got) === JSON.stringify(want)) passed++;
  else failed.push(`${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
}
async function until(f, want, what, ms = 3000) {
  const end = Date.now() + ms;
  let got;
  do { got = await f(); if (JSON.stringify(got) === JSON.stringify(want)) break; await sleep(50); } while (Date.now() < end);
  is(got, want, what);
}

async function tests() {
  await send("Runtime.enable");
  await send("Log.enable");
  await send("Page.enable");
  await send("Emulation.setFocusEmulationEnabled", { enabled: true });
  await until(() => js("typeof S !== 'undefined' && S.ready"), true, "starts");
  await sleep(400); // the window appears and takes the focus
  await js("grid.focus()");

  // Typing, moving and formulas
  await enter("Item"); await enter("Flights"); await enter("Hotel"); await enter("Food");
  is(await cursor(), "A5", "Enter moves down");
  await keys("ggl"); await enter("Cost"); await enter("1230 AUD"); await enter("4 * 210 AUD"); await enter("260 AUD");
  await keys("=SUM(");
  await click(1, 1);
  is(await js("editor.value"), "=SUM(B2", "clicking a cell inserts its name");
  await dragTo([1, 1], [3, 1]);
  is(await js("editor.value"), "=SUM(B2:B4", "dragging inserts a range");
  await type(")"); await until(() => js("$('preview').textContent"), "2,330.00 AUD", "live preview");
  await keys("<CR><Esc>");
  is(await shown("B5"), "2,330.00 AUD", "sum");
  await keys("<Tab>"); await key("i"); await type("12/3/2027"); await keys("<Esc>");
  is([await cursor(), await shown("C6")], ["C6", "12/03/2027"], "Esc saves and stays; region dates");

  // Enter and Tab keep typing in the next cell; Escape stops
  await js("move(19, 0)"); await keys("i"); await type("one"); await keys("<Tab>"); await type("two"); await keys("<CR>");
  is([await js("mode()"), await js("cellName(editing.r, editing.c)")], ["INSERT", "B21"], "still typing after Tab and Enter");
  await type("three"); await keys("<S-Tab>"); await type("four"); await keys("<Esc>");
  is([await js("mode()"), await cursor()], ["NORMAL", "A21"], "Escape stops typing");
  is([await shown("A20"), await shown("B20"), await shown("B21"), await shown("A21")], ["one", "two", "three", "four"], "each cell is saved");
  await keys("k"); await keys("i<CR><Esc>"); is([await shown("A20"), await shown("A21")], ["one", "four"], "passing through changes nothing");
  await keys("4u"); is(await js("S.used.r"), 5, "and it undoes cell by cell");

  // Vim movement
  await keys("gg0"); is(await cursor(), "A1", "gg 0");
  await keys("3j"); is(await cursor(), "A4", "count");
  await keys("w"); is(await cursor(), "B4", "w");
  await keys("G"); is(await cursor(), "B6", "G");
  await keys("4G$"); is(await cursor(), "B4", "4G $");
  await keys("}"); is(await cursor(), "B5", "}");
  await keys("b"); is(await cursor(), "B4", "b");
  await keys("gg/hotel<CR>"); is(await cursor(), "A3", "search");
  await shot("grid");

  // Color, selection, help
  await keys("gg0vlgc"); await shot("colors"); await keys("3");
  await keys("4jvlgc4");
  is(await js("[at(0,0).bg, at(0,1).bg, at(4,1).bg]"), ["yellow", "yellow", "green"], "gc colors");
  await keys("gg0lvG"); await until(() => js("$('stats').textContent.includes('Sum 4,660.00 AUD')"), true, "selection sum");
  await keys("<Esc><F1>"); await shot("help"); is(await js("$('sheet-help').hidden"), false, "help opens"); await keys("<Esc>");
  await keys("gg0j>"); is(await js("width(0)"), 125, "wider"); await keys("u"); is(await js("width(0)"), 110, "undo width");

  // Console and agent
  await command("B5 / 2");
  is(await js("S.console.at(-1).output"), "1,165.00 AUD", "console calculates");
  await command("nonsense"); is(await js("S.console.at(-1).ok"), false, "console errors");
  await keys(":"); await keys("<Up><Up>"); is(await js("line.value"), "B5 / 2", "console history"); await js("line.value = ''"); await keys("<Esc>");
  cli("set", "A7", "Agent was here"); cli("set", "A5:D5", "color", "teal");
  await until(() => shown("A7"), "Agent was here", "agent edits appear live");
  await until(() => js("S.console.at(-1).source"), "agent", "agent commands appear in the console");
  await keys("2u"); is([await shown("A7"), await js("at(4,1).bg")], ["", "green"], "undo the agent's changes");
  await keys("<C-r>"); is(await shown("A7"), "Agent was here", "redo"); await keys("u");

  // Results go on the line below
  is(await js("(() => { const e = log.lastChild; return e.querySelector('.out').getBoundingClientRect().top >= e.querySelector('.in').getBoundingClientRect().bottom; })()"), true, "results are on the next line");

  // The console can sit beside the grid
  const boxes = () => js("[grid, panel].map((e) => { const b = e.getBoundingClientRect(); return [b.left, b.top, b.right, b.bottom].map(Math.round); })");
  const beside = ([g, p]) => p[0] === g[2] && p[1] === g[1] && p[3] === g[3], below = ([g, p]) => p[1] === g[3] && p[0] === g[0] && p[2] === g[2];
  const pull = async (dx, dy) => {
    const [x, y] = await js("(() => { const b = $('sizer').getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; })()");
    await mouse("mousePressed", x, y); await mouse("mouseMoved", x + dx, y + dy); await mouse("mouseReleased", x + dx, y + dy); await settle();
  };
  const high = await js("panel.offsetHeight");
  await command("config console right"); is(beside(await boxes()), true, "console to the right"); await shot("side");
  const wide = await js("panel.offsetWidth");
  await pull(-60, 0); is(await js("panel.offsetWidth"), wide + 60, "drag to change its width");
  await pull(-5000, 0); is(await js("grid.clientWidth > 100"), true, "the grid always keeps some room"); await pull(300, 0);
  const kept = await js("panel.offsetWidth");
  const flip = () => js("document.dispatchEvent(new KeyboardEvent('keydown', { code: 'Backquote', key: '~', ctrlKey: true, shiftKey: true }))").then(settle);
  await flip(); is([below(await boxes()), await js("panel.offsetHeight")], [true, high], "Ctrl+Shift+` moves it back below");
  await pull(0, -40); is(await js("panel.offsetHeight"), high + 40, "drag to change its height"); await pull(0, 40);
  await flip(); is([beside(await boxes()), await js("panel.offsetWidth")], [true, kept], "each place remembers its size");
  await js("toggleConsole(false)"); is(await js("panel.offsetWidth === 0 && Math.abs(grid.getBoundingClientRect().right - document.documentElement.getBoundingClientRect().right) < 0.1"), true, "hiding it gives the grid the full width");
  await js("toggleConsole(true); grid.focus()"); await command("config console bottom"); is(below(await boxes()), true, "and back to the bottom");

  // Suggestions
  const offers = () => js("offers.map((o) => o.text)");
  await keys(":"); await type("col"); await until(offers, ["color ", "COLUMN("], "suggests commands"); await shot("suggest");
  await keys("<Tab>"); is(await js("line.value"), "color ", "Tab completes");
  await type("A1:B1 "); await until(async () => (await offers()).slice(0, 3), ["red", "orange", "yellow"], "suggests colors");
  await keys("<Down><Down><Down><CR>"); is(await js("line.value"), "color A1:B1 yellow", "the arrow keys choose and Enter takes it");
  await keys("<CR>"); is(await js("[line.value, S.console.at(-1).input]"), ["", "color A1:B1 yellow"], "Enter then runs it"); 
  await type("5 kj to "); await until(async () => (await offers())[0], "cal", "suggests units that fit"); is((await offers()).includes("USD"), false, "and not others");
  await keys("<Esc>"); is([await js("list.hidden"), await js("document.activeElement === line")], [true, true], "Escape closes the suggestions first");
  await js("line.value = ''"); await type("5 k"); await keys("<CR>"); is(await js("S.console.at(-1).input"), "5 k", "Enter runs what was typed");
  await type("conf"); await key("Tab"); await settle(); is(await js("line.value"), "config ", "a quick Tab works"); await js("line.value = ''; hideOffers()");
  await type("B5 /"); await until(offers, ["B5 / 2"], "suggests lines used before");
  const [ox, oy] = await js("(() => { const b = list.firstChild.getBoundingClientRect(); return [b.left + 20, b.top + 8]; })()");
  await mouse("mousePressed", ox, oy); await mouse("mouseReleased", ox, oy); is(await js("[line.value, document.activeElement === line]"), ["B5 / 2", true], "clicking one takes it");
  await js("line.value = ''; hideOffers()"); await keys("<Esc>");

  // Asking the AI
  const last = (n = 1) => js(`(({ source, input, output, ok }) => [source, input, output, ok])(S.console.at(-${n}))`);
  const idle = (what) => until(() => js("$('ai').hidden"), true, what, 15000);
  const before = await js("JSON.stringify([...S.cells])"), lines = await js("S.console.length");
  await command("ai make the first 5 rows alternate colors");
  await until(last, ["ai", "Colored rows 1 to 5 blue and gray.", "", true], "the AI answers", 15000);
  await idle("and is done");
  is(await js("[0,1,2,3,4].map((r) => at(r, 1).bg)"), ["blue", "gray", "blue", "gray", "blue"], "the AI changes the sheet");
  is(await js(`S.console.slice(${lines}).map((x) => x.source)`), ["you", "ai", "ai", "ai", "ai", "ai", "ai"], "its commands are listed under yours");
  await shot("ai");
  await keys("u"); is(await js("JSON.stringify([...S.cells].sort((a, b) => a[0] - b[0]))") === JSON.stringify(JSON.parse(before).sort((a, b) => a[0] - b[0])), true, "one undo takes back the whole request");
  await keys("gg0vjl"); await js("focusConsole()"); await type("ai and these"); await keys("<CR>");
  await until(async () => (await last())[1].startsWith("{"), true, "the AI answers again", 15000);
  is(JSON.parse((await last())[1]), { bad: true, selected: "A1:B2", tab: "Sheet1 (in use: A1:C6)", remembers: true }, "it knows what you are looking at");
  is([await shown("H2"), await shown("H3")], ["1", ""], "it stops at a command that fails");
  await keys("<Esc><Esc>"); await keys("u");
  await command("ai work slowly"); await until(() => shown("H1"), "started", "a slow request starts", 15000);
  is(await js("$('ai').hidden"), false, "progress is shown"); await shot("ai-working");
  await command("ai something else"); is((await last())[2].includes("still working"), true, "one request at a time");
  await enter("typed meanwhile"); is(await js("[...S.cells.values()].some((x) => x.input === 'typed meanwhile')"), true, "you can keep working"); await keys("u");
  await keys(":<C-c>"); await idle("Ctrl+C stops it"); is((await last())[1].startsWith("Stopped"), true, "and says so");
  await keys("<Esc>"); await keys("u"); is(await shown("H1"), "", "a stopped request can be undone");
  await command("ai signed out"); await until(async () => (await last())[2], "Claude is not signed in. Type: ai login", "explains signing in", 15000);
  await idle("ready again"); await command("ai"); is((await last())[3], false, "ai alone explains itself");

  // Tabs
  await keys("<C-t>"); is(await js("S.tabs.length"), 2, "new tab");
  await enter("=Sheet1!B5*2"); is(await shown("A1"), "4,660.00 AUD", "other tabs");
  await command("tab rename Double"); is(await js("S.tabs[1].name"), "Double", "rename tab");
  await keys("gT"); is(await js("S.tab"), 1, "gT");
  await keys("gg0"); await command("def half(x) = x / 2");
  await keys("6G"); await enter("half(10)"); is(await shown("A6"), "5", "own functions"); await keys("u");

  // Copy and paste, including with other programs
  const kinds = ps("Add-Type -A System.Windows.Forms; $d=[Windows.Forms.Clipboard]::GetDataObject(); if($d -and $d.GetFormats().Count -and -not [Windows.Forms.Clipboard]::ContainsText()){'other'}else{'text'}").trim();
  if (kinds === "other") console.log("  skipped clipboard tests, to keep the image or files you have copied");
  else {
    const mine = Buffer.from(ps("$t=Get-Clipboard -Raw; if($t){[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($t))}").trim(), "base64").toString();
    const put = (t) => ps(`Set-Clipboard -Value ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('${Buffer.from(t).toString("base64")}')))`);
    try {
      await keys("gg02jyyp"); is([await shown("A4"), await shown("B4"), await shown("B6")], ["Hotel", "840.00 AUD", "3,170.00 AUD"], "yy p makes room");
      await keys("u"); is([await shown("A4"), await shown("B5")], ["Food", "2,330.00 AUD"], "undo paste");
      await keys("dd"); is([await cursor(), await shown("A4")], ["A4", "Total"].map((x, i) => i ? "" : x), "dd"); await keys("u");
      await keys("gg0vjl<C-c>");
      is(ps("Get-Clipboard -Raw").trimEnd(), "Item\tCost\r\nFlights\t1,230.00 AUD", "other programs get tab-separated text");
      is(/<td style="background-color:#fbe59a">Item<\/td>/.test(ps("Add-Type -A System.Windows.Forms; [Windows.Forms.Clipboard]::GetText('Html')")), true, "and an HTML table with colors");
      await keys("5G0ll"); await keys("v2j<Esc>");
      await keys("1G$ll"); is(await cursor(), "D1", "empty place"); await keys("<C-v>");
      is([await shown("D1"), await shown("E2"), await js("at(0,3).bg")], ["Item", "1,230.00 AUD", "yellow"], "paste a block"); await keys("u");
      await keys("5G0l<C-c>"); await keys("l<C-v>"); is(await js("at(4,2)?.input"), "=SUM(C2:C4)", "pasted formulas move"); await keys("u");
      put('a\t5 USD\n"two\nlines"\t=1+1\n'); await keys("gg0G0jj<C-v>"); 
      const row = await js("S.cur.r");
      is(await js(`[[0,0],[0,1],[1,0],[1,1]].map(([r,c]) => at(${row}+r,c)?.display)`), ["a", "5.00 USD", "two lines", "2"], "paste from other programs"); await keys("u");
      ps(`Add-Type -A System.Windows.Forms; $h='<html><body><!--StartFragment--><table><tr><td style="background-color:#00ff00">x</td><td>7</td></tr></table><!--EndFragment--></body></html>'; $head="Version:0.9\`r\`nStartHTML:{0:D10}\`r\`nEndHTML:{1:D10}\`r\`nStartFragment:{2:D10}\`r\`nEndFragment:{3:D10}\`r\`n"; $n=($head -f 0,0,0,0).Length; $s=$head -f $n,($n+$h.Length),($n+$h.IndexOf('<table')),($n+$h.IndexOf('<!--End')); $d=New-Object Windows.Forms.DataObject; $d.SetData('HTML Format',$s+$h); $d.SetData('UnicodeText',"x\`t7"); [Windows.Forms.Clipboard]::SetDataObject($d,$true)`);
      await keys("<C-v>"); is(await js("[at(S.cur.r,S.cur.c).bg, at(S.cur.r,S.cur.c+1).display]"), ["#00ff00", "7"], "colors from other programs"); await keys("u");
      await keys("2G0lx"); is([await shown("B2"), await shown("B5")], ["", "1,100.00 AUD"], "x cuts"); await keys("p"); is(await shown("B5"), "2,330.00 AUD", "p puts it back");
    } finally {
      if (mine) put(mine);
    }
  }

  // More editing
  await keys("gg02G0"); await keys("o"); await type("New"); await keys("<Esc>"); is([await cursor(), await shown("A3"), await js("at(5,1).input")], ["A3", "New", "=SUM(B2:B5)"], "o inserts a row and ranges grow"); await keys("2u");
  await keys("G0j"); await enter("x1"); await keys(".."); is(await js("S.cells.get(key(S.cur.r, 0))?.display"), "x1", ". repeats"); await keys("2u"); is(await shown("B5"), "2,330.00 AUD", "back to the start");
  await command("config vim off"); await js("move(9, 5)"); await keys("5+5<CR>");
  is(await shown("F10"), "10", "without vim, typing edits at once");
  await js("line.focus()"); await type("config vim on"); await keys("<CR><Esc>"); is(await js("S.config.vim"), "on", "vim back on");

  // Themes
  for (const t of ["dark", "light"]) {
    await command(`config theme ${t}`);
    await until(() => js("matchMedia('(prefers-color-scheme: dark)').matches"), t === "dark", `${t} theme`);
    await sleep(200);
    await shot(t);
  }

  // A large sheet stays quick
  const rows = Array.from({ length: 20000 }, (_, i) => `${i}\t=A${i + 1}*2`).join("\n");
  await command("tab new Big");
  execFileSync(join(dirname(exe), "qcalc.exe"), ["--tab", "Big", "paste", "A1"], { env, input: rows });
  await until(() => shown("B20000"), "39998", "40,000 cells load", 15000);
  await keys("G0"); is(await cursor(), "A20000", "G in a large sheet");
  const t0 = Date.now(); await enter("1"); console.log(`  an edit with 40,000 cells takes ${Date.now() - t0} ms`);
  await js("new Promise(requestAnimationFrame)"); is(await js("body.children.length < 600"), true, "only what is visible is drawn");
  is(problems, [], "no script errors");
}

try {
  await connect();
  await tests();
} catch (e) {
  failed.push(`stopped: ${e.stack}`);
  await shot("failure").catch(() => {});
} finally {
  if (problems.length) console.log("  script errors:", problems);
  ws?.close();
  app.kill();
  await sleep(500);
  try { rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* WebView2 may still be closing */ }
}
console.log(`${passed} passed, ${failed.length} failed`);
for (const f of failed) console.log(`  FAILED ${f}`);
process.exit(failed.length ? 1 : 0);
