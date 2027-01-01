# Working on Quick Calc

What the code does not make obvious. [README.md](README.md) covers what the app does, the folders and
the build commands. Each source file starts with a comment on its purpose.

## Before you change or push anything

- **Pushing to `main` publishes.** GitHub Actions builds https://shafqat.dev/vim-sheets/ from it and does
  not run the tests, so run them first. The repository is public.
- **Another agent may be working in this folder.** Look at `git status` and `git log origin/main..` first.
  Commit only your own files or lines, by name rather than `git add -A`, and leave other edits alone.
- **Do not test on the user's workbook**, `~/.quick-calc/quick-calc.db`. Set `QCALC_DB` to a temporary file
  when running the app or `qcalc` by hand. The tests already do.

## One interface, two hosts

`ui/` runs unchanged in the desktop app and in browsers. It calls `window.quickCalc` if that exists
(`web/src/host.js`), and Tauri (`app/src/main.rs`) otherwise, so:

- A new call from `ui/app.js` needs an answer in both places.
- Engine code must also build for `wasm32-unknown-unknown`: no files, threads, clock or network there. What
  the browser provides instead is in `crates/engine/src/host.rs`.
- `web/build.mjs` replaces exact pieces of `ui/index.html` and `ui/style.css`, and stops with "Expected
  exactly one" if they changed. Update it with them.
- The web page allows connections only to the addresses in the policy in `web/build.mjs`.
- shafqat.dev has other pages, so names in `localStorage` start with `quick-calc-` on the web. Paths must be
  relative, because the site is in a subfolder.
- JavaScript in formulas may come from someone else's file. On the web, run it only in QuickJS
  (`web/src/script.js`), never in the page.

Commands belong in `crates/engine/src/command.rs`. The console, `qcalc`, the MCP server and `ai` all share
them. Add new ones to `help` there and to the suggestions in `complete.rs`.

## Testing

| Changed | Run |
|---|---|
| `crates/` | `cargo test --workspace` |
| `ui/`, `app/` | `npm test` and `npm run test:web` |
| `web/`, `crates/web` | `npm run test:web` |

- **The desktop window test needs Quick Calc closed**, because only one copy can be open. A running copy also
  locks its own `.exe` against rebuilding. If the user has it open, ask before closing it.
- **Run one copy of each window test at a time.** They use fixed ports (9333, 9334 and 9335), so two copies
  drive the same page and fail with scrambled typing, such as `=SU=MS(UM(`. `tests/ui.mjs web` and
  `tests/web.mjs` can run side by side.
- **`ui/` is built into the desktop `.exe`.** If a change there does not show up, touch `app/build.rs` and
  build again. After any change, rebuild with `npm run web` before running the web tests directly.
- The tests use stand-ins for Claude and Chrome's model, so they do not show that real replies work.
- If `cargo` is not found, add `~/.cargo/bin` to `PATH`.
