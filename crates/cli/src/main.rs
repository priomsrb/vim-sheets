//! `qcalc`: drives the same workbook as the app, from scripts and LLM agents.

mod mcp;

use qcalc_engine::book::{default_path, Cell, Edit};
use qcalc_engine::{command, rates, Book};
use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;

const USAGE: &str = "\
qcalc - calculate, and drive Quick Calc from scripts and LLM agents

  qcalc 5 USD to AUD             calculate something
  qcalc set A1 \"=SUM(B1:B3)\"     change a cell (the open app updates live)
  qcalc get A1:C10 --json        read cells with full-precision values
  type data.tsv | qcalc paste A1  fill cells from tab-separated text
  type cmds.txt | qcalc batch     run one command per line
  qcalc export FILE              save a copy of everything, which the web version can open too
  qcalc import FILE              replace everything with such a copy (undo brings it back)
  qcalc mcp                      run as an MCP server over stdin/stdout
  qcalc help                     every command

Options: --tab NAME   work in this tab (default: the one shown in the app)
         --as NAME    name shown in the app's console (default: agent)
         --json       machine-readable output
Put a formula in quotes so that the shell leaves it alone.
Data is in ~/.quick-calc/quick-calc.db, or the file named by QCALC_DB.
Changes made with the same QCALC_GROUP undo as one step.";

/// Runs a command and shows it in the shared console, fetching exchange rates if needed.
fn run(book: &mut Book, tab: i64, source: &str, line: &str) -> command::Reply {
    let mut reply = command::run(book, tab, source, line);
    if reply.code == Some("#RATES") && book.rates().is_empty() {
        // A failed "set" already changed the cell, so only the answer is worked out again.
        match rates::fetch().and_then(|r| book.store_rates(&r)) {
            Ok(()) => reply = command::run(book, tab, source, line),
            Err(e) => reply.output = e,
        }
    }
    if !command::is_read_only(line) && !line.trim().eq_ignore_ascii_case("cls") {
        let _ = book.log_console(tab, source, line, &reply.output, reply.ok);
    }
    reply
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut json = false;
    let mut source = None;
    let mut tab_name = None;
    // Options are only read before the command or at the very end, so formulas are left alone.
    loop {
        let at_end = args.len().checked_sub(1);
        if args.first().is_some_and(|a| a == "--json") {
            args.remove(0);
            json = true;
        } else if at_end.is_some_and(|i| args[i] == "--json") {
            args.pop();
            json = true;
        } else if let Some(i) = [Some(0), args.len().checked_sub(2)]
            .into_iter()
            .flatten()
            .find(|i| args.len() > i + 1 && matches!(args[*i].as_str(), "--tab" | "--as"))
        {
            let value = args.remove(i + 1);
            if args.remove(i) == "--tab" { tab_name = Some(value) } else { source = Some(value) }
        } else {
            break;
        }
    }
    if args.is_empty() || ["--help", "-h"].contains(&args[0].as_str()) {
        say(USAGE);
        return ExitCode::SUCCESS;
    }
    match real_main(&args, json, source.as_deref(), tab_name.as_deref()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Prints without failing when the reader has gone away (`qcalc ... | head -1`).
fn say(s: &str) {
    let _ = writeln!(std::io::stdout(), "{s}");
}

fn stdin() -> Result<String, String> {
    if std::io::stdin().is_terminal() {
        return Err("Pipe the data in, for example: type data.tsv | qcalc paste A1".into());
    }
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s.trim_start_matches('\u{feff}').to_string())
}

fn real_main(args: &[String], json: bool, named: Option<&str>, tab_name: Option<&str>) -> Result<bool, String> {
    let mut book = Book::open(&default_path())?;
    book.group = std::env::var("QCALC_GROUP").ok();
    let source = named.unwrap_or("agent");
    let mut tab = match tab_name {
        Some(n) => book.tab_named(n).ok_or_else(|| format!("There is no tab called {n}"))?.id,
        None => book.active_tab(),
    };
    if args[0] == "mcp" {
        mcp::serve(book, named, tab_name.map(|_| tab));
        return Ok(true);
    }
    let line = args.join(" ");
    match args[0].as_str() {
        "get" if json => {
            let (t, rect, _) = command::target(&book, tab, &args[1..].join(" "))?;
            say(&book.cells_json(t, rect).to_string());
            Ok(true)
        }
        "paste" => {
            let (t, rect, _) = command::target(&book, tab, &args[1..].join(" "))?;
            let cells: Vec<Vec<Cell>> = stdin()?
                .lines()
                .map(|l| l.split('\t').map(|c| Cell { input: c.into(), bg: None }).collect())
                .collect();
            let n: usize = cells.iter().map(Vec::len).sum();
            book.edit(source, &line, Edit::Paste { tab: t, row: rect.r0, col: rect.c0, cells, origin: None, insert: false, cover: None })?;
            let msg = format!("{n} cells");
            let _ = book.log_console(tab, source, &line, &msg, true);
            say(&msg);
            Ok(true)
        }
        "export" | "import" => {
            let [verb, file] = args else { return Err(format!("Use: qcalc {} FILE", args[0])) };
            let fail = |e: std::io::Error| format!("{file}: {e}");
            if verb == "export" {
                std::fs::write(file, book.export()).map_err(fail)?;
                say(&format!("Saved a copy in {file}"));
            } else {
                book.import(source, &std::fs::read_to_string(file).map_err(fail)?)?;
                let _ = book.log_console(tab, source, &line, "Replaced everything with this file. To go back: undo", true);
                say("Replaced everything with this file. To go back: qcalc undo");
            }
            Ok(true)
        }
        "batch" => {
            let mut all = true;
            for l in stdin()?.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let r = run(&mut book, tab, source, l);
                tab = r.tab.unwrap_or(tab);
                all &= r.ok;
                print_reply(&r, json);
            }
            Ok(all)
        }
        _ => {
            let r = run(&mut book, tab, source, &line);
            print_reply(&r, json);
            Ok(r.ok)
        }
    }
}

fn print_reply(r: &command::Reply, json: bool) {
    if json {
        say(&serde_json::json!({ "ok": r.ok, "output": r.output }).to_string());
    } else if r.ok {
        say(&r.output);
    } else {
        eprintln!("{}", r.output);
    }
}
