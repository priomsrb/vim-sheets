//! Suggestions for an unfinished console line.

use crate::book::{Book, COLORS};
use crate::command::{self, CONFIG};
use crate::parser::sheet_prefix;
use crate::units;
use crate::value::Value;
use crate::functions;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Suggestion {
    /// What to insert.
    pub text: String,
    pub hint: String,
    /// How much before the caret it replaces, in UTF-16 units as JavaScript counts them.
    pub replace: usize,
}

const MOST: usize = 8;
const MOST_HISTORY: usize = 3;

/// Commands, with a space after those that need more.
const COMMANDS: &[(&str, &str)] = &[
    ("set ", "A1 value"),
    ("get ", "A1:C10"),
    ("clear ", "A1:C3 [all]"),
    ("color ", "A1:D1 green"),
    ("fill ", "A1:A10"),
    ("insert ", "row 3 [count]"),
    ("delete ", "row 3 [count]"),
    ("width ", "B 140"),
    ("tab ", "name, new, rename, delete"),
    ("goto ", "A1"),
    ("find ", "text"),
    ("def ", "tax(x) = x * 0.1"),
    ("undef ", "function"),
    ("functions", "list them all"),
    ("undo", "[count]"),
    ("redo", "[count]"),
    #[cfg(target_arch = "wasm32")]
    ("export", "save a copy of everything as a file"),
    #[cfg(target_arch = "wasm32")]
    ("import", "open a saved file"),
    ("ai ", "ask the AI to do something"),
    ("rates ", "[update]"),
    ("config ", "[key value]"),
    ("help", "[function]"),
    ("cls", "empty this tab's console"),
];

struct List {
    typed: String,
    items: Vec<Suggestion>,
}

impl List {
    fn new(typed: &str) -> List {
        List { typed: typed.into(), items: vec![] }
    }
    fn starts(&self, text: &str) -> bool {
        text.to_lowercase().starts_with(&self.typed.to_lowercase())
    }
    fn push(&mut self, text: impl Into<String>, hint: impl Into<String>) {
        let s = Suggestion { text: text.into(), hint: hint.into(), replace: self.typed.encode_utf16().count() };
        if s.text != self.typed && !self.items.iter().any(|i| i.text == s.text) {
            self.items.push(s);
        }
    }
    /// Adds it if it starts with what was typed.
    fn add(&mut self, text: impl Into<String>, hint: impl Into<String>) {
        let text = text.into();
        if self.starts(&text) {
            self.push(text, hint);
        }
    }
}

/// Suggestions for the text before the caret, best first.
pub fn complete(book: &Book, tab: i64, before: &str) -> Vec<Suggestion> {
    let line = before.trim_start_matches([':', ' ']);
    if line.is_empty() || line.starts_with('/') {
        return vec![];
    }
    let mut out = match line.split_once(' ') {
        None => {
            let mut l = List::new(line);
            for (c, hint) in COMMANDS {
                l.add(*c, *hint);
            }
            l.items.extend(calculation(book, tab, line));
            l.items
        }
        Some((verb, rest)) => arguments(book, tab, &verb.to_lowercase(), rest),
    };
    let past = history(book, tab, line);
    out.truncate(MOST - past.len());
    out.extend(past.into_iter().filter(|p| !out.iter().any(|o| o.text == p.text)).collect::<Vec<_>>());
    out
}

fn history(book: &Book, tab: i64, line: &str) -> Vec<Suggestion> {
    let mut l = List::new(line);
    if line.trim().chars().count() < 2 {
        return vec![];
    }
    for c in book.console(tab, 200).unwrap_or_default().iter().rev().filter(|c| c.source == "you") {
        if l.items.len() == MOST_HISTORY {
            break;
        }
        if !c.input.trim().eq_ignore_ascii_case(line.trim()) {
            l.add(c.input.clone(), "used before");
        }
    }
    l.items
}

fn arguments(book: &Book, tab: i64, verb: &str, rest: &str) -> Vec<Suggestion> {
    let rest = rest.trim_start();
    let word = rest.rsplit(' ').next().unwrap_or("");
    let done: Vec<&str> = rest[..rest.len() - word.len()].split_whitespace().collect();
    let mut l = List::new(word);
    match (verb, &done[..]) {
        ("set" | "get" | "clear" | "color" | "colour" | "fill" | "goto", []) => tabs(book, &mut l),
        ("color" | "colour", [_]) | ("set", [_, "color" | "colour"]) => {
            for c in COLORS.iter().chain(&["none"]) {
                l.add(*c, "");
            }
        }
        ("set", [_, ..]) => {
            if done.len() == 1 && !word.is_empty() {
                l.add("color ", "red, green, ...");
            }
            let input = command::target(book, tab, rest).map(|t| t.2).unwrap_or_default();
            // The target is trimmed, but the space before an unfinished unit matters.
            let space = if rest.ends_with(' ') { " " } else { "" };
            l.items.extend(calculation(book, tab, &format!("{input}{space}")));
        }
        ("clear", [_]) => l.add("all", "colors too"),
        ("insert" | "delete", []) => {
            l.add("row ", "3 [count]");
            l.add("col ", "B [count]");
        }
        ("width", [_]) => l.add("auto", "the usual width"),
        ("tab" | "tabs", _) => return tab_command(book, rest),
        ("undef", []) => {
            for f in book.funcs.values() {
                l.add(f.name.clone(), format!("({})", f.params));
            }
        }
        ("help", []) if !word.is_empty() => {
            for (n, args) in functions::LIST {
                l.add(*n, format!("({args})"));
            }
        }
        ("rates", []) => l.add("update", "download them now"),
        ("config", []) => {
            for (k, ..) in CONFIG {
                l.add(format!("{k} "), command::config(book, k));
            }
        }
        ("config", [key]) => {
            let c = CONFIG.iter().find(|c| c.0 == *key);
            for v in c.map_or(&[][..], |c| c.1) {
                l.add(*v, if command::config(book, key) == *v { "now" } else { "" });
            }
            if *key == "hotkey" {
                l.add("off", "");
            }
        }
        ("ai", []) if !word.is_empty() => {
            l.add("stop", "end the current request");
            #[cfg(not(target_arch = "wasm32"))]
            l.add("login", "sign in to Claude");
            #[cfg(target_arch = "wasm32")]
            l.add("setup", "choose which AI to use");
        }
        (v, _) if COMMANDS.iter().any(|c| c.0.trim_end() == v) => {}
        _ => return calculation(book, tab, &format!("{verb} {rest}")),
    }
    l.items
}

/// Tab names may have spaces, so these look at everything typed after the command.
fn tab_command(book: &Book, rest: &str) -> Vec<Suggestion> {
    let delete = rest.strip_prefix("delete ");
    let mut l = List::new(delete.unwrap_or(rest));
    if delete.is_none() {
        for (t, hint) in [("new ", "[name]"), ("rename ", "new name"), ("delete ", "[name]"), ("list", "")] {
            l.add(t, hint);
        }
    }
    for t in &book.tabs {
        l.add(t.meta.name.clone(), "tab");
    }
    l.items
}

/// The start of a reference to another tab.
fn tabs(book: &Book, l: &mut List) {
    if l.typed.is_empty() {
        return;
    }
    for t in &book.tabs {
        let text = sheet_prefix(&t.meta.name);
        if l.starts(&t.meta.name) || l.starts(&text) {
            l.push(text, "tab");
        }
    }
}

/// Functions, units and tab names inside a calculation.
fn calculation(book: &Book, tab: i64, text: &str) -> Vec<Suggestion> {
    if text.starts_with('\'') || text.matches('"').count() % 2 == 1 {
        return vec![];
    }
    let run = text.chars().rev().take_while(|c| c.is_alphanumeric() || "_$€£¥₹°".contains(*c)).map(char::len_utf8).sum::<usize>();
    let mut start = text.len() - run;
    // In "5km" the number is not part of the word.
    start += text[start..].chars().take_while(char::is_ascii_digit).count();
    let (left, word) = text.split_at(start);
    let mut l = List::new(word);
    let before = left.trim_end();
    let last = before.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
    if left.ends_with(' ') && ["to", "in", "as"].contains(&last.to_lowercase().as_str()) {
        let amount = before[..before.len() - last.len()].trim_end();
        let from = match book.evaluate(tab, amount) {
            Value::Num(_, u) if !u.is_none() => Some(u),
            _ => None,
        };
        if from.is_some() || !word.is_empty() {
            add_units(&mut l, from.as_ref());
        }
    } else if word.is_empty() {
        return vec![];
    } else if last.chars().next().is_some_and(|c| c.is_ascii_digit()) && before.ends_with(|c: char| c.is_ascii_digit()) {
        add_units(&mut l, None);
    } else {
        if word.chars().count() > 1 {
            for f in book.funcs.values() {
                l.add(if f.params.is_empty() { format!("{}()", f.name) } else { format!("{}(", f.name) }, f.params.clone());
            }
            for (n, args) in functions::LIST {
                l.add(if args.is_empty() { format!("{n}()") } else { format!("{n}(") }, *args);
            }
        }
        tabs(book, &mut l);
    }
    l.items
}

/// Units that start with what was typed, then those whose full name does. With `from`, only other
/// units that it can be converted to.
fn add_units(l: &mut List, from: Option<&units::Unit>) {
    let fits = |name: &str| from.is_none_or(|f| units::find(name).is_some_and(|u| u != *f && u.dim() == f.dim()));
    let known = || units::COMMON.iter().copied().chain(units::currencies().map(|c| (c, ""))).filter(|(n, _)| fits(n));
    for (name, full) in known() {
        l.add(name, full);
    }
    if !l.typed.is_empty() && !known().any(|u| u.0 == l.typed) {
        for (name, full) in known().filter(|u| !u.1.is_empty()) {
            if l.starts(full) {
                l.push(name, full);
            }
        }
    }
}
