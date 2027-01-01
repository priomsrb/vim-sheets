//! The command language used by the console, the `qcalc` tool and the MCP server.

use crate::book::{parse_color, Book, Edit, Rect, Result, COLORS};
use crate::functions;
use crate::parser::{self, col_number, Expr, Options};
use crate::value::Value;
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
pub struct Reply {
    pub ok: bool,
    pub output: String,
    /// The tab to show afterwards, when the command switched tabs.
    pub tab: Option<i64>,
    /// A block to select afterwards.
    pub select: Option<Rect>,
    /// The error code, such as `#RATES`, when a calculation failed.
    pub code: Option<&'static str>,
}

fn say(s: impl Into<String>) -> Result<Reply> {
    Ok(Reply { ok: true, output: s.into(), ..Reply::default() })
}

#[cfg(not(target_arch = "wasm32"))]
macro_rules! here {
    ($desktop:literal, $web:literal) => { $desktop };
}
#[cfg(target_arch = "wasm32")]
macro_rules! here {
    ($desktop:literal, $web:literal) => { $web };
}

pub const HELP: &str = concat!("\
5 USD to AUD            calculate anything, including cells: B5 / 2
set A1 5 USD to AUD     fill a cell or range (references adjust across a range)
get A1:C10              show cells
clear A1:C3             empty cells (add \"all\" to remove colors too)
color A1:D1 green       red orange yellow green teal blue purple pink gray #rrggbb none
fill A1:A10             copy the first row down, or the first cell across
insert row 3 [count]    also: insert col B, delete row 3, delete col B
width B 140             column width, or \"auto\"
tab [name]              go to a tab; also: tab new, tab rename, tab delete, tab list
goto A1, find text      move the cursor
def tax(x) = x * 0.1    make a function in JavaScript; also: undef, functions
ai color the totals     ask the AI to do something; also: ai stop, ", here!("ai login", "ai setup"), "
undo [n], redo [n]      undo anyone's changes, including an agent's
rates [update]          exchange rate status
config [key value]      ", here!("theme, hotkey, tray, vim, console (right or bottom)", "theme, vim, console (right or bottom)\nexport, import          save a copy of everything as a file, or open one"), "
cls                     empty this tab's console");

/// Settings that can be changed with `config`: name, allowed values, default.
pub const CONFIG: &[(&str, &[&str], &str)] = &[
    ("theme", &["system", "light", "dark"], "system"),
    ("vim", &["on", "off"], "on"),
    #[cfg(not(target_arch = "wasm32"))]
    ("tray", &["on", "off"], "on"),
    #[cfg(not(target_arch = "wasm32"))]
    ("hotkey", &[], "ctrl+alt+c"),
    ("console", &["right", "bottom"], "right"),
];

pub fn config(book: &Book, key: &str) -> String {
    let default = CONFIG.iter().find(|c| c.0 == key).map_or("", |c| c.2);
    book.setting(key).unwrap_or(default).to_string()
}

/// Splits off a target such as `A1`, `A1:B3` or `'My tab'!A1`.
pub fn target(book: &Book, tab: i64, text: &str) -> Result<(i64, Rect, String)> {
    let text = text.trim_start();
    let mut quoted = false;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            quoted ^= *c == '\'';
            !quoted && (c.is_whitespace() || *c == '=')
        })
        .map_or(text.len(), |(i, _)| i);
    let (word, rest) = text.split_at(end);
    if word.is_empty() {
        return Err("Say which cell, for example A1 or A1:C3".into());
    }
    let opt = Options { implicit: false, date_pattern: "", is_function: &|_| false };
    let parsed = parser::parse(word, 0, &opt).ok();
    let Some(Expr::Ref(r)) = parsed.as_ref().map(|p| &p.expr) else {
        return Err(format!("{word} is not a cell or range. Try A1 or A1:C3"));
    };
    let tab = match &r.sheet {
        Some(s) => book.tab_named(s).ok_or_else(|| format!("There is no tab called {s}"))?.id,
        None => tab,
    };
    let b = r.b.unwrap_or(r.a);
    let rect = if r.cols {
        Rect { r0: 0, c0: r.a.col, r1: book.extent(tab).0.max(1) - 1, c1: b.col }
    } else {
        Rect { r0: r.a.row, c0: r.a.col, r1: b.row, c1: b.col }
    };
    Ok((tab, rect, rest.trim().to_string()))
}

/// Runs one line. `source` names who ran it, for the undo history.
pub fn run(book: &mut Book, tab: i64, source: &str, line: &str) -> Reply {
    book.refresh().and_then(|_| dispatch(book, tab, source, line.trim())).unwrap_or_else(|e| Reply {
        ok: false,
        output: e,
        ..Reply::default()
    })
}

/// True for commands that only look, which are not worth showing in the shared console.
pub fn is_read_only(line: &str) -> bool {
    let verb = line.split_whitespace().next().unwrap_or("").to_lowercase();
    matches!(verb.as_str(), "get" | "help" | "functions" | "ai") || line.trim().eq_ignore_ascii_case("tab list")
}

fn dispatch(book: &mut Book, tab: i64, source: &str, line: &str) -> Result<Reply> {
    let (verb, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(a, b)| (a, b.trim()));
    let named = |t: i64, r: Rect, b: &Book| {
        if t == tab { r.name() } else { format!("{}{}", parser::sheet_prefix(&b.tab(t).unwrap().meta.name), r.name()) }
    };
    match verb.to_lowercase().as_str() {
        "" => say(""),
        "help" => help(rest),
        "ai" => Err("ai works in the console of the Quick Calc window".into()),
        "set" => {
            let (t, rect, input) = target(book, tab, rest)?;
            let words: Vec<&str> = input.split_whitespace().collect();
            if let ["color" | "colour", c] = words[..] {
                if parse_color(c).is_ok() {
                    return dispatch(book, tab, source, &format!("color {} {c}", named(t, rect, book)));
                }
            }
            if input.is_empty() {
                return Err("Say what to put there. To empty cells use: clear A1".into());
            }
            let input = assigned(book, t, &input);
            book.edit(source, line, Edit::Fill { tab: t, rect, input })?;
            let first = book.value(t, rect.r0, rect.c0);
            let shown = first.display(book.date_format());
            let more = if rect.count() > 1 { format!(" and {} more", rect.count() - 1) } else { String::new() };
            let mut reply = say(format!("{} = {shown}{more}", named(t, Rect::cell(rect.r0, rect.c0), book)))?;
            if let Value::Err(e) = first {
                reply.ok = false;
                reply.code = Some(e.code);
                reply.output += &format!(" ({})", e.msg);
            }
            Ok(reply)
        }
        "get" => {
            let (t, rect, _) = target(book, tab, rest)?;
            let cells = book.view(t, Some(rect));
            let lines: Vec<String> = cells
                .iter()
                .filter(|c| !c.input.is_empty())
                .map(|c| {
                    let name = parser::cell_name(c.row, c.col);
                    let note = c.note.as_ref().map(|n| format!("  ({n})")).unwrap_or_default();
                    if c.input == c.display { format!("{name}  {}", c.display) } else { format!("{name}  {}  <- {}{note}", c.display, c.input) }
                })
                .collect();
            say(if lines.is_empty() { "Empty".into() } else { lines.join("\n") })
        }
        "clear" => {
            let (t, rect, mode) = target(book, tab, rest)?;
            if !["", "all"].contains(&mode.as_str()) {
                return Err("Use: clear A1:C3, or clear A1:C3 all".into());
            }
            book.edit(source, line, Edit::Clear { tab: t, rect, color: mode == "all" })?;
            say(format!("Cleared {}", named(t, rect, book)))
        }
        "color" | "colour" => {
            let (t, rect, c) = target(book, tab, rest)?;
            if c.is_empty() {
                return Err(format!("Say which color: {}, #rrggbb or none", COLORS.join(", ")));
            }
            book.edit(source, line, Edit::Color { tab: t, rect, color: Some(c) })?;
            let n = rect.count();
            say(format!("{n} cell{}", if n == 1 { "" } else { "s" }))
        }
        "fill" => {
            let (t, rect, _) = target(book, tab, rest)?;
            if rect.count() == 1 {
                return Err("Choose a range, for example fill A1:A10".into());
            }
            book.edit(source, line, Edit::FillDown { tab: t, rect })?;
            say(format!("Filled {}", named(t, rect, book)))
        }
        v @ ("insert" | "delete") => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            let usage = format!("Use: {v} row 3 [count], or {v} col B [count]");
            let (what, at) = match words[..] {
                [w, a] | [w, a, _] => (w.to_lowercase(), a),
                _ => return Err(usage),
            };
            let count: u32 = words.get(2).map_or(Ok(1), |n| n.parse()).map_err(|_| usage.clone())?;
            let rows = what.starts_with("row");
            let at = if rows {
                at.parse::<u32>().ok().filter(|n| *n >= 1).map(|n| n - 1)
            } else if what.starts_with("col") {
                col_number(at)
            } else {
                None
            }
            .ok_or(usage)?;
            let e = if v == "insert" { Edit::Insert { tab, rows, at, count } } else { Edit::Delete { tab, rows, at, count } };
            book.edit(source, line, e)?;
            let plural = if count == 1 { "" } else { "s" };
            say(format!("{}ed {count} {}{plural}", if v == "insert" { "Insert" } else { "Delet" }, if rows { "row" } else { "column" }))
        }
        "width" => {
            let usage = "Use: width B 140, or width B auto";
            let (c, w) = rest.split_once(char::is_whitespace).ok_or(usage)?;
            let col = col_number(c).ok_or(usage)?;
            let width = if w.trim() == "auto" { None } else { Some(w.trim().parse().map_err(|_| usage)?) };
            book.edit(source, line, Edit::Width { tab, col, width })?;
            say("Done")
        }
        "tab" | "tabs" => tabs(book, tab, source, line, rest),
        "goto" => {
            let (t, rect, _) = target(book, tab, rest)?;
            Ok(Reply { ok: true, output: named(t, rect, book), tab: Some(t), select: Some(rect), code: None })
        }
        "find" => {
            let needle = rest.to_lowercase();
            if needle.is_empty() {
                return Err("Say what to look for, for example find hotel".into());
            }
            let hits: Vec<_> = book
                .view(tab, None)
                .into_iter()
                .filter(|c| c.input.to_lowercase().contains(&needle) || c.display.to_lowercase().contains(&needle))
                .collect();
            let Some(first) = hits.first() else { return Err(format!("{rest} was not found in this tab")) };
            let names: Vec<_> = hits.iter().take(50).map(|c| parser::cell_name(c.row, c.col)).collect();
            Ok(Reply { select: Some(Rect::cell(first.row, first.col)), ..say(names.join(" "))? })
        }
        "def" => {
            let usage = "Use: def tax(x) = x * 0.1, or def f(a, b) = { ...; return a }";
            let (head, body) = rest.split_once('=').ok_or(usage)?;
            let (name, params) = head.trim().strip_suffix(')').and_then(|h| h.split_once('(')).ok_or(usage)?;
            let (name, params) = (name.trim().to_string(), params.trim().to_string());
            book.edit(source, line, Edit::Define { name: name.clone(), params: params.clone(), body: body.trim().into() })?;
            say(format!("Defined {name}({params})"))
        }
        "undef" => {
            book.edit(source, line, Edit::Undefine { name: rest.into() })?;
            say(format!("Removed {rest}"))
        }
        "functions" => {
            let own: Vec<String> = book.funcs.values().map(|f| format!("{}({}) = {}", f.name, f.params, f.body)).collect();
            let built: Vec<&str> = functions::LIST.iter().map(|f| f.0).collect();
            say(if own.is_empty() { built.join(" ") } else { format!("{}\n{}", own.join("\n"), built.join(" ")) })
        }
        v @ ("undo" | "redo") => {
            let n: usize = if rest.is_empty() { 1 } else { rest.parse().map_err(|_| format!("Use: {v} or {v} 3"))? };
            let mut out = vec![];
            let mut at = None;
            for _ in 0..n.min(1000) {
                let Some(u) = (if v == "undo" { book.undo()? } else { book.redo()? }) else { break };
                at = u.at.or(at);
                out.push(format!("{}: {}", if v == "undo" { "Undid" } else { "Redid" }, u.label));
            }
            if out.is_empty() {
                return Err(format!("There is nothing to {v}"));
            }
            let at = at.filter(|(t, ..)| book.tab(*t).is_some());
            let tab = at.map(|a| a.0);
            Ok(Reply { tab, select: at.map(|(_, r, c)| Rect::cell(r, c)), ..say(out.join("\n"))? })
        }
        "rates" => {
            if rest == "update" {
                // In a browser, the page has downloaded them already.
                #[cfg(not(target_arch = "wasm32"))]
                book.store_rates(&crate::rates::fetch()?)?;
            }
            say(match book.rates_day() {
                Some(d) => format!("{} currencies, rates from {d}", book.rates().len()),
                None => "No exchange rates yet. Use: rates update".into(),
            })
        }
        "config" => {
            if rest.is_empty() {
                let all: Vec<_> = CONFIG.iter().map(|c| format!("{} {}", c.0, config(book, c.0))).collect();
                return say(all.join("\n"));
            }
            let (key, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let c = CONFIG.iter().find(|c| c.0 == key).ok_or_else(|| format!("Unknown setting {key}. Type config to list them"))?;
            let value = value.trim().to_lowercase();
            if !value.is_empty() {
                if !c.1.is_empty() && !c.1.contains(&value.as_str()) {
                    return Err(format!("{key} can be {}", c.1.join(", ")));
                }
                book.set_setting(key, Some(&value))?;
            }
            say(format!("{key} {}", config(book, key)))
        }
        "cls" => {
            book.clear_console(tab)?;
            say("")
        }
        _ => {
            let v = book.evaluate(tab, line);
            if let Value::Err(e) = &v {
                let unknown = e.code == "#NAME?" && !line.contains(|c: char| !c.is_alphanumeric());
                let msg = if unknown { format!("Unknown command {line}. Type help to see what works") } else { format!("{} {}", e.code, e.msg) };
                return Ok(Reply { ok: false, output: msg, code: Some(e.code), ..Reply::default() });
            }
            let text = v.display(book.date_format());
            say(if matches!(v, Value::Empty) { "Empty".into() } else { text })
        }
    }
}

/// Allows `set A1 = 5` as well as `set A1 5`.
fn assigned(book: &Book, tab: i64, input: &str) -> String {
    let Some(body) = input.strip_prefix('=').filter(|b| b.starts_with(' ')) else { return input.into() };
    let body = body.trim();
    if book.is_calculation(body) {
        return body.into();
    }
    match book.evaluate(tab, &format!("={body}")) {
        Value::Err(e) if e.code == "#NAME?" || e.code == "#ERROR!" => body.into(),
        _ => format!("={body}"),
    }
}

fn tabs(book: &mut Book, tab: i64, source: &str, line: &str, rest: &str) -> Result<Reply> {
    let (sub, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(a, b)| (a, b.trim()));
    let find = |b: &Book, n: &str| b.tab_named(n).map(|t| t.id).ok_or_else(|| format!("There is no tab called {n}"));
    match sub {
        "" | "list" => say(book
            .tabs
            .iter()
            .map(|t| format!("{} {}", if t.id == tab { "*" } else { " " }, t.meta.name))
            .collect::<Vec<_>>()
            .join("\n")),
        "new" => {
            let name = (!arg.is_empty()).then(|| arg.to_string());
            book.edit(source, line, Edit::NewTab { name })?;
            let t = book.tabs.last().unwrap();
            Ok(Reply { tab: Some(t.id), ..say(format!("Added {}", t.meta.name))? })
        }
        "rename" => {
            if arg.is_empty() {
                return Err("Use: tab rename New name".into());
            }
            book.edit(source, line, Edit::RenameTab { tab, name: arg.into() })?;
            say(format!("Renamed to {arg}"))
        }
        "delete" => {
            let id = if arg.is_empty() { tab } else { find(book, arg)? };
            let name = book.tab(id).unwrap().meta.name.clone();
            book.edit(source, line, Edit::DeleteTab { tab: id })?;
            let show = if id == tab { book.tabs[0].id } else { tab };
            Ok(Reply { tab: Some(show), ..say(format!("Deleted {name}. Use undo to bring it back"))? })
        }
        _ => {
            let id = find(book, rest)?;
            Ok(Reply { tab: Some(id), ..say(format!("In {}", book.tab(id).unwrap().meta.name))? })
        }
    }
}

fn help(topic: &str) -> Result<Reply> {
    if topic.is_empty() {
        return say(HELP);
    }
    let t = topic.trim_end_matches("()").to_uppercase();
    match functions::LIST.iter().find(|f| f.0 == t) {
        Some((n, args)) => say(format!("{n}({args})")),
        None => Err(format!("There is no help for {topic}. Type help or functions")),
    }
}
