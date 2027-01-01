# Quick Calc

A spreadsheet calculator for Windows with vim keys, units, currencies and dates. A console beside
the grid is shared with LLM agents, so you can see and undo what they do.

## Using it

| Type this in a cell or the console | To get |
|---|---|
| `5+3`, `2^10`, `20% * 50` | arithmetic (no `=` needed) |
| `5 USD to AUD`, `$5 to EUR` | currencies, at daily rates |
| `5 kj to cal`, `5 ft 3 in to cm`, `60 km/h * 30 min` | units (`cal` means food calories) |
| `12 Mar 2027 + 4 days`, `3/4/2027 + 1 month` | dates, in your Windows region's order |
| `=SUM(A1:A5)`, `IF(B2 > 5, "big", "small")`, `Trip!B5 * 2` | formulas and references |
| `=JS("a * 2", A1)` | JavaScript |
| `'5+3` | plain text |

Anything that does not read as a calculation stays text. A cell reference alone, such as `Q1`, is a
label; write `=Q1` to use the cell.

- **Open from anywhere:** Ctrl+Alt+C. Closing the window keeps the app in the tray. Right-click the
  tray icon to quit, or to start it with Windows.
- **Help:** F1 lists the keys. `help` in the console lists the commands.
- **Tabs:** Ctrl+N makes a new one. Each tab has its own console, which shows what was typed there and
  what agents did there.
- **Suggestions** appear as you type in the console. Tab takes the first one; the arrow keys choose
  another. Enter runs the line.
- **Settings**, in the console: `config theme dark`, `config hotkey ctrl+alt+k` (or `off`),
  `config tray off`, `config vim off`, `config console bottom` (or `right`; the button in the
  console's corner or Ctrl+Shift+backtick switches).
- **Your own functions:** `def tax(x) = x * 0.1` in the console, then `tax(B5)` in a cell. Scripts
  cannot reach files or the network, and stop after 250 ms.
- **Other programs:** Ctrl+C copies what you see, with colors. Ctrl+Shift+C copies bare numbers, so
  that Google Sheets or Excel can calculate with amounts that have a unit here.

Good to know: `-2^2` is -4, as in mathematics (Google Sheets says 4). `$` means US dollars.
`VLOOKUP` matches exactly unless its fourth argument is `TRUE`.

Everything is saved at once to `%USERPROFILE%\.quick-calc\quick-calc.db`. To back it up, quit the app
and copy that file.

## Asking the AI

Type `ai` and a request in the console:

```
ai make the first 5 rows alternate colors
ai add a total under these numbers
ai what did I spend the most on?
```

It knows the current tab, the selected cells and the last few console lines. Its commands appear in
the console as it works, and one undo takes back the whole request. `ai stop`, or Ctrl+C in the
console, ends it early.

This needs [Claude Code](https://claude.com/claude-code). Type `ai login` once to sign in. Requests
count towards your Claude plan, and the cells and console lines it reads are sent to Anthropic. It is
given only Quick Calc's tools, so it cannot open your files or run programs.

## Web version

**https://shafqat.dev/vim-sheets/**

The same calculator runs entirely in a browser, with no server behind it. Every push to `main` builds
and publishes it with GitHub Pages. `npm run web -- --serve` builds it into `web/dist` and opens it on
this computer. It needs the WebAssembly target once: `rustup target add wasm32-unknown-unknown`.

- **Sheets are kept in the browser** they were made in, and work offline after the first visit. Nobody
  else can see them, but clearing the site's data deletes them. File > Save a copy (or `export`) makes
  a file, and File > Open a copy (or `import`) brings it back or takes it elsewhere.
- **Moving between the app and the web:** `qcalc export copy.json` and `qcalc import copy.json` use the
  same file. Opening one replaces everything, and undo brings it back.
- **`ai`** uses either the model built into desktop Chrome, which is free and runs on the computer, or
  Claude with the visitor's own API key, which is kept in their browser. `ai setup` shows the choices.
- **Different from the app:** no tray icon, hotkey, `qcalc` or agents. Browsers keep Ctrl+N and
  Ctrl+T for themselves, so Alt+T makes a tab.

## Agents and scripts

`qcalc.exe` is installed next to the app and works on the same data, whether or not the app is open.

```powershell
qcalc 5 USD to AUD
qcalc set A1 "=SUM(B1:B3)"
qcalc get A1:C10 --json
qcalc --tab Trip color A1:D1 green
```

It is also an MCP server. To add it to Claude Code:

```powershell
claude mcp add --scope user quick-calc -- "$env:LOCALAPPDATA\Quick Calc\qcalc.exe" mcp
```

## Building

Needs Rust, Node.js and the Visual Studio C++ build tools.

```powershell
npm install
npm run package   # the installer goes to target/release/bundle/nsis
npm test          # quit Quick Calc first; the window test opens the real app on temporary data
npm run test:web  # builds the web version and tests it in Chrome, without a window
```

| Folder | What it holds |
|---|---|
| `crates/engine` | parsing, calculation, units, dates, storage, undo and commands |
| `crates/cli` | `qcalc`, including the MCP server |
| `crates/web` | the engine as WebAssembly |
| `web` | the web version: browser storage, clipboard, files, `ai`, and its build |
| `app` | the window, tray, hotkey and clipboard (Tauri) |
| `ui` | the grid and console, in plain JavaScript with no build step |
| `tests` | the window tests, for the app and the web version |

Set `QCALC_DB` to use a different data file.

Exchange rates by [Exchange Rate API](https://www.exchangerate-api.com).

Quick Calc is free to use and change under the [MIT license](LICENSE).
