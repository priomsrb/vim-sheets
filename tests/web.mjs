// Tests what only the web version has: saving in the browser, several browser tabs, its clipboard,
// files, JavaScript formulas, the AI choices and working offline.
// Run with: npm run web && node tests/web.mjs      It opens Chrome without a window, on a new profile.
// Replies from the exchange rate service and from AIs are made up here, so nothing is sent out.
import { cpSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { attach, chrome, is, report, result, sleep, until } from "./driver.mjs";
import { serve } from "../web/serve.mjs";

const PORT = 9335, dir = mkdtempSync(join(tmpdir(), "qcalc-web-"));
// A copy of the site, to publish a new version of it later. Only this first one has part-old.js.
const site = join(dir, "site"), edit = (f, change) => writeFileSync(join(site, f), change(readFileSync(join(site, f), "utf8")));
cpSync(join(import.meta.dirname, "../web/dist"), site, { recursive: true });
writeFileSync(join(site, "part-old.js"), "// old");
edit("sw.js", (s) => s.replace('"app.js"', '"part-old.js","app.js"'));
const { server, url } = await serve(0, site);
const app = chrome(dir, PORT);
const page = await attach(PORT, { web: true });
const { send, js, settle, keys, type, enter, command, shown, cursor, shot, problems } = page;
const ready = () => until(() => js("typeof S !== 'undefined' && !!S.ready"), true, "starts", 8000);
const last = () => js("(({ source, input, output, ok }) => [source, input, output, ok])(S.console.at(-1))");

// ------------------------------------------------------------------ made-up services

const names = ["AUD", "EUR", "GBP", "JPY", "CAD", "CHF", "CNY", "NZD", "INR", "SEK"];
let rates = 1.5, claude = [], asked = [];
async function answer(p, { requestId, request }) {
  const headers = [["access-control-allow-origin", "*"], ["access-control-allow-headers", "*"], ["content-type", "application/json"]].map(([name, value]) => ({ name, value }));
  const reply = (body, responseCode = 200) => p.send("Fetch.fulfillRequest", { requestId, responseCode, responseHeaders: headers, body: Buffer.from(JSON.stringify(body)).toString("base64") });
  if (request.method === "OPTIONS") return reply({});
  if (request.url.includes("er-api")) {
    if (!rates) return p.send("Fetch.failRequest", { requestId, errorReason: "InternetDisconnected" });
    const now = Math.floor(Date.now() / 1000);
    return reply({ result: "success", time_last_update_unix: now, time_next_update_unix: now + 86400, rates: { USD: 1, ...Object.fromEntries(names.map((n) => [n, rates])) } });
  }
  asked.push({ headers: request.headers, body: JSON.parse(request.postData) });
  const next = claude.shift();
  if (next === "wait") return; // never answered
  if (next === 401) return reply({ type: "error", error: { type: "authentication_error", message: "invalid x-api-key" } }, 401);
  return reply({ id: `msg_${asked.length}`, type: "message", role: "assistant", model: "claude-opus-5-6", stop_sequence: null, usage: { input_tokens: 1, output_tokens: 1 }, ...next });
}
async function prepare(p) {
  await p.start();
  p.on("Fetch.requestPaused", (x) => answer(p, x));
  await p.send("Fetch.enable", { patterns: [{ urlPattern: "https://open.er-api.com/*" }, { urlPattern: "https://api.anthropic.com/*" }] });
}
const use = (name, input) => ({ stop_reason: "tool_use", content: [{ type: "tool_use", id: `toolu_${name}`, name, input }] });
const end = (text) => ({ stop_reason: "end_turn", content: [{ type: "text", text }] });

async function tests() {
  await prepare(page);
  await send("Page.navigate", { url });
  await ready();
  is((await js("$('message').textContent")).includes("F1 for help"), true, "newcomers get a hint"); await shot("web-first");

  // Everything is kept
  await enter("5 kg"); await enter("=A1*2"); await command("color A2 green"); await command("width B 200");
  await send("Page.reload"); await sleep(300); await ready();
  is([await shown("A2"), await js("at(1,0).bg"), await js("width(1)")], ["10 kg", "green", 200], "a reload keeps everything");
  is(await js("S.console.at(-1).input"), "width B 200", "and the console");
  await keys("2u"); is([await shown("A2"), await js("at(1,0).bg ?? null"), await js("width(1)")], ["10 kg", null, 110], "and undo");
  await keys("<C-r>"); is(await js("at(1,0).bg"), "green", "and redo");

  // Exchange rates
  await command("10 USD to AUD"); is(await last(), ["you", "10 USD to AUD", "15.00 AUD", true], "currencies");
  rates = 2; await command("rates update"); await command("10 USD to AUD"); is((await last())[2], "20.00 AUD", "rates update");
  rates = 0; await command("rates update"); is((await last()).slice(2), ["Could not download exchange rates. Check your connection", false], "no connection"); rates = 2;
  await command("config"); is((await last())[2].split("\n").map((l) => l.split(" ")[0]), ["theme", "vim", "console"], "no settings for the desktop only");
  is(await js(`quickCalc.invoke("peek", { tab: S.tab, text: "=TODAY()" }).then((p) => p.text)`), await js("new Intl.DateTimeFormat(undefined, { day: '2-digit', month: '2-digit', year: 'numeric' }).format()"), "today, as written in this region");

  // JavaScript runs in its own interpreter
  const calc = async (s) => { await command(s); return (await last())[2]; };
  is(await calc('=JS("a * 2", 21)'), "42", "JavaScript");
  is(await calc('=JS("[typeof window, typeof fetch, typeof document, typeof indexedDB].join()")'), "undefined,undefined,undefined,undefined", "scripts cannot reach the page or the network");
  is(await calc('=JS("new Date(a.getFullYear(), a.getMonth() + 1, 1)", 2027-03-05) - 2027-04-01'), "0 days", "dates go in and out");
  is(await calc('=JS("a.map(r => r[0]).length", A1:A2)'), "2", "ranges");
  is((await calc('=JS("{ while (true) {} }")')).includes("250 ms"), true, "endless scripts are stopped");
  is((await calc('=JS("{ const x = []; while (true) x.push(new Array(1e6).fill(1)); }")')).startsWith("#JS!"), true, "greedy scripts are stopped");
  is((await calc('=JS("{ const f = () => f() + 1; return f(); }")')).startsWith("#JS!"), true, "and endless recursion");
  is((await calc('=JS("nope.x")')).includes("nope"), true, "errors are explained");
  is(await calc("def tax(x) = x * 0.1"), "Defined tax(x)", "own functions"); is(await calc("tax(50)"), "5", "work");
  is((await calc("def bad(x) = x +")).includes("Error"), true, "a wrong definition is refused");
  await command("set D1 tax(200)");
  await send("Page.reload"); await sleep(300); await ready(); is(await shown("D1"), "20", "own functions work after a reload");

  // Long and deep formulas do not run out of stack
  const big = await js(`(async () => {
    const t = S.tab, nest = (x) => "ABS(IF(TRUE,".repeat(28) + x + "))".repeat(28);
    const cells = [{ row: 0, col: 25, input: "1" }];
    for (let r = 1; r < 3000; r++) cells.push({ row: r, col: 25, input: "=" + nest("Z" + r) + "+1" });
    cells.push({ row: 0, col: 24, input: "=" + "1+".repeat(2000) + "1" });
    for (let r = 0; r < 1000; r++) cells.push({ row: r, col: 23, input: "=X" + ((r + 1) % 1000 + 1) + "+1" });
    await quickCalc.invoke("edit", { label: "deep", edits: [{ op: "set", tab: t, cells }] });
    await pull();
    return [at(2999, 25).display, at(0, 24).display, at(0, 23).display];
  })()`);
  is(big, ["3000", "2001", "#CIRC!"], "long and deep formulas"); await keys("u");
  for (const s of ["=" + "1+".repeat(20000) + "1", "=" + "(".repeat(5000) + "1", "=" + "-".repeat(40000) + "1", "=2" + "^2".repeat(5000)]) await js(`quickCalc.invoke("peek", { tab: S.tab, text: ${JSON.stringify(s)} })`);
  is(await calc("1+1"), "2", "nor do hostile ones");

  // Copy and paste
  await keys("gg0vj<C-c>"); await js("move(0, 2)"); await keys("<C-v>"); await until(() => shown("C2"), "10 kg", "paste");
  is([await shown("C1"), await js("at(1, 2).input"), await js("at(1, 2).bg")], ["5 kg", "=C1*2", "green"], "pasted formulas move and keep their color"); await keys("u");
  await keys("gg0yyp"); is(await shown("A2"), "5 kg", "yy p"); await keys("u");
  await keys("gg0");
  await js(`(() => { const d = new DataTransfer(); d.setData("text/plain", "x\\t7"); d.setData("text/html", '<table><tr><td style="background-color:#00ff00">x</td><td>7</td></tr></table>'); document.activeElement.dispatchEvent(new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true })); })()`);
  await settle(); is(await js("[at(0,0).input, at(0,0).bg, at(0,1).input]"), ["x", "#00ff00", "7"], "paste from other programs"); await keys("u");

  // Keys that the browser leaves to the page
  await keys("<A-t>"); is(await js("S.tabs.length"), 2, "Alt+T makes a tab"); await keys("u");
  await keys("<F1>"); is(await js("[$('help-box').textContent.includes('Alt+T'), $('help-box').textContent.includes('ZZ'), $('help-box').textContent.includes('undefined')]"), [true, false, false], "help fits the web version"); await shot("web-help"); await keys("<Esc>");
  await keys("ZZ"); is((await js("$('message').textContent")).startsWith("Everything is saved"), true, "ZZ");

  // Two browser tabs
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const two = await attach(PORT, { id: targetId, web: true });
  await prepare(two); await two.send("Page.navigate", { url });
  await until(() => two.js("typeof S !== 'undefined' && !!S.ready"), true, "a second browser tab starts", 8000);
  await two.js("move(9, 0)"); await two.enter("from two"); await until(() => shown("A10"), "from two", "changes appear in the other browser tab");
  await two.command("tab new Second"); await js("move(10, 0)"); await enter("from one");
  await two.enter("still here"); is(await two.js("[S.tabs.find((t) => t.id === S.tab).name, at(0, 0).input]"), ["Second", "still here"], "each shows its own sheet");
  const count = (p) => p.js("window.pulls = 0, listen('changed', () => pulls++), new Promise((r) => setTimeout(() => r(pulls), 700))");
  is(await Promise.all([count(page), count(two)]), [0, 0], "and they do not keep waking each other");
  await Promise.all([js("Promise.all(Array.from({ length: 20 }, (_, i) => edit('a', { op: 'set', tab: 1, cells: [{ row: 20 + i, col: 0, input: '1' }] })))"), two.js("Promise.all(Array.from({ length: 20 }, (_, i) => edit('b', { op: 'set', tab: 1, cells: [{ row: 20 + i, col: 1, input: '1' }] })))")]);
  is(await calc("=SUM(A21:B40)"), "40", "changes at the same moment are all kept");
  is(two.problems, [], "no script errors in the second browser tab");
  two.close(); await send("Target.closeTarget", { targetId });
  await command("undo 44"); is(await js("[S.tabs.length, S.used.r]"), [1, 1], "undo is shared");

  // Files
  await send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: dir });
  const before = await js("quickCalc.invoke('sync', { tab: 1, full: true }).then((d) => JSON.stringify(d.cells.sort((a, b) => a.row - b.row || a.col - b.col)))");
  await command("export"); let file;
  await until(() => !!(file = readdirSync(dir).find((f) => /^quick-calc-.*\.json$/.test(f))), true, "export saves a file", 5000);
  await until(() => { try { return JSON.parse(readFileSync(join(dir, file), "utf8")).functions[0].name; } catch { return ""; } }, "tax", "with everything in it");
  await command("clear A1:Z99 all"); await command("undef tax"); await enter("other work");
  await send("Page.setInterceptFileChooserDialog", { enabled: true });
  const open = async (path) => {
    const chosen = new Promise((ok) => page.on("Page.fileChooserOpened", ok));
    await keys(":"); await type("import"); await keys("<CR>");
    await send("DOM.setFileInputFiles", { files: [path], backendNodeId: (await chosen).backendNodeId });
    await sleep(300); await settle(); await keys("<Esc>");
  };
  await open(join(dir, file));
  is(await js("JSON.stringify([...S.cells.values()].sort((a, b) => a.row - b.row || a.col - b.col))"), before, "import brings it all back");
  is(await calc("tax(50)"), "5", "with its functions");
  await command("undo"); is(await js("[...S.cells.values()].map((x) => x.input)"), ["other work"], "and can be undone"); await command("undo 3");
  writeFileSync(join(dir, "bad.json"), "{\"hello\": 1}"); await open(join(dir, "bad.json"));
  is((await js("$('message').textContent")).startsWith("This is not a Quick Calc file"), true, "other files are refused"); is(await shown("A2"), "10 kg", "and change nothing");

  // Choosing an AI
  const idle = (what) => until(() => js("$('ai').hidden"), true, what, 8000);
  await keys(":"); await type("ai color the first row"); await keys("<CR>"); await until(() => js("!!$('ai-setup')?.open"), true, "without an AI, the choices open"); await shot("web-ai");
  is((await last()).slice(0, 2), ["ai", ""], "and the console says so");
  await js("$('ai-key').value = 'hello'; $('ai-save').click()"); is((await js("$('ai-claude').textContent")).includes("sk-ant-"), true, "a wrong key is refused");
  await js("$('ai-key').value = 'sk-ant-test-1234'; $('ai-save').click()"); await until(() => js("$('ai-claude').textContent"), "Ready, with the key ending in 1234.", "a key is kept");
  is(await js("[$('ai-key').value, document.querySelector('[name=ai][value=claude]').checked]"), ["", true], "and used"); await js("$('ai-setup').close(); grid.focus()");

  // Claude
  claude = [use("run_command", { command: "color A1:D1 blue\ncolor A2:D2 gray" }), use("set_cells", { cells: { A5: "=A1*3" } }), end("Colored two rows.")];
  await command("ai color the first rows"); await until(last, ["ai", "Colored two rows.", "", true], "Claude answers", 8000); await idle("and is done");
  is(await js("[at(0,0).bg, at(1,0).bg, at(4,0).display]"), ["blue", "gray", "15 kg"], "and changes the sheet");
  const first = asked[0].body;
  is([first.model, first.tools.length, first.fallbacks, first.messages[0].content.includes("Request: color the first rows"), asked[2].body.messages.length], ["claude-opus-5-6", 4, "default", true, 5], "the request");
  is(JSON.stringify(asked.map((a) => a.body)).includes("sk-ant"), false, "the key is only sent as the key");
  await keys("u"); is(await js("[at(0,0).bg ?? null, at(1,0).bg, at(4,0) ?? null]"), [null, "green", null], "one undo takes it all back");
  claude = [use("run_command", { command: "set H1 1\nnonsense\nset H2 2" }), end("Sorry.")]; asked = [];
  await command("ai fail"); await until(async () => (await last())[1], "Sorry.", "Claude hears of errors", 8000); await idle("done");
  is([asked[1].body.messages[2].content[0].is_error, JSON.stringify(asked[1].body).includes("Line 2 failed: nonsense")], [true, true], "with the reason"); await keys("u");
  claude = ["wait"]; await command("ai wait"); await until(() => js("$('ai').hidden"), false, "progress is shown");
  await command("ai again"); is((await last())[2].includes("still working"), true, "one request at a time");
  await command("ai stop"); await idle("it can be stopped"); await until(async () => (await last())[1].slice(0, 7), "Stopped", "and says so");
  claude = [401]; await command("ai hello"); await until(async () => (await last())[2], "Claude did not accept the key. To change it: ai setup", "a refused key is explained", 8000); await idle("done");
  await send("Browser.grantPermissions", { permissions: ["clipboardReadWrite", "clipboardSanitizedWrite"] });
  is((await js("quickCalc.invoke('copy', { tab: 1, rect: { r0: 0, c0: 0, r1: 9, c1: 9 }, rows: false, plain: false }).then(() => navigator.clipboard.readText())")).includes("sk-ant"), false, "the key is not in what you copy");
  is(readFileSync(join(dir, file), "utf8").includes("sk-ant"), false, "or save");

  // Chrome's model, with a stand-in
  await send("Page.addScriptToEvaluateOnNewDocument", { source: `
    window.seen = [];
    window.LanguageModel = { availability: async () => localStorage.model ?? "downloadable", create: async (o) => {
      if (o.monitor) { const m = new EventTarget(); o.monitor(m); m.dispatchEvent(Object.assign(new Event("downloadprogress"), { loaded: 0.5 })); localStorage.model = "available"; }
      return { destroy() {}, prompt: async (p, x) => { seen.push({ p, system: o.initialPrompts?.[0].content, schema: x.responseConstraint }); return JSON.stringify(window.replies.shift()); } };
    } };` });
  await js("localStorage.removeItem('quick-calc-claude-key'); localStorage.removeItem('quick-calc-ai')");
  await send("Page.reload"); await sleep(300); await ready();
  await command("ai setup"); await until(() => js("$('ai-get')?.hidden"), false, "offers to download Chrome's model"); is(await js("seen.length"), 0, "but does not do it unasked");
  await js("$('ai-get').click()"); await until(() => js("$('ai-chrome').textContent"), "Ready.", "it is downloaded on a click"); await js("$('ai-setup').close(); grid.focus()");
  await js(`window.replies = [{ commands: ["color A1:D1 nocolor", "set B9 1"], answer: "x" }, { commands: ["color A1:D1 pink"], answer: "Colored row 1 pink." }]`);
  await command("ai make row 1 pink"); await until(last, ["ai", "Colored row 1 pink.", "", true], "Chrome's model answers, after correcting a mistake", 8000); await idle("done");
  is([await js("at(0,0).bg"), await shown("B9")], ["pink", ""], "and changes the sheet");
  is(await js("[seen[0].p.includes('A2: =A1*2 (shows 10 kg)'), seen[0].p.includes('Request: make row 1 pink'), seen[1].p.includes('nocolor'), seen[0].system.includes('color A1:D1 green'), seen[0].schema.required.length]"), [true, true, true, true, 2], "it gets the cells, the request and its mistakes");
  await js("window.replies = [{ commands: [], answer: 'The total is 15 kg.' }]"); await command("ai what is the total?"); await until(async () => (await last())[1], "The total is 15 kg.", "questions change nothing", 8000); await idle("done"); await keys("u");

  // A new version
  await until(() => js("navigator.serviceWorker.ready.then((r) => !!r.active)"), true, "keeps a copy of the page", 8000);
  rmSync(join(site, "part-old.js"));
  edit("index.html", (s) => s.replace("<html", "<html data-new"));
  edit("sw.js", (s) => s.replace('"part-old.js",', "").replace(/VERSION = "\w+"/, 'VERSION = "new"'));
  await send("Page.reload"); await sleep(300); await ready();
  await until(() => js("navigator.serviceWorker.getRegistration().then(async (r) => !r.installing && !r.waiting && r.active.state === 'activated' && await caches.has('quick-calc-new'))"), true, "a new version takes over while the page is open", 8000);
  is(await js("fetch('part-old.js').then((r) => r.text())"), "// old", "an open page can still load its old parts");
  await send("Page.reload"); await sleep(300); await ready(); is(await js("'new' in document.documentElement.dataset"), true, "and a reload shows the new version");

  // Without a connection
  await new Promise((ok) => { server.close(ok); server.closeAllConnections(); }); rates = 0;
  await send("Page.reload"); await sleep(300); await ready();
  await until(() => shown("A2"), "10 kg", "opens without a connection"); is(await calc('=JS("a + 1", 1)'), "2", "and calculates"); is(await calc("10 USD to AUD"), "20.00 AUD", "with the last rates");
  is(await cursor(), "A1", "at the start");
  is(problems.filter((p) => !/er-api|ERR_/.test(p)), [], "no script errors");
}

try {
  await tests();
} catch (e) {
  result.failed.push(`stopped: ${e.stack}`);
  await shot("web-failure").catch(() => {});
} finally {
  page.close();
  app.kill();
  server.close();
  await sleep(500);
  try { rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* Chrome may still be closing */ }
}
process.exit(report());
