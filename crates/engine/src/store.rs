//! Where a workbook is kept between runs.

use crate::book::{Cell, Change, ConsoleLine, Func, Result, Tab, TabMeta};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const HISTORY_LIMIT: i64 = 1000;
/// How many console lines each tab keeps.
pub const CONSOLE_LIMIT: i64 = 500;

pub struct Saved {
    pub tabs: Vec<Tab>,
    pub funcs: BTreeMap<String, Func>,
    pub settings: BTreeMap<String, String>,
}

/// An edit in the undo history.
#[derive(Serialize, Deserialize)]
pub struct Past {
    #[serde(skip)]
    pub id: i64,
    pub source: String,
    pub label: String,
    /// The list of changes, as JSON.
    pub changes: String,
    pub group: Option<String>,
}

pub trait Store: Send {
    /// Whether another process changed something since the last load.
    fn changed(&mut self) -> Result<bool>;
    fn load(&mut self) -> Result<Saved>;

    fn begin(&mut self) -> Result<()>;
    fn commit(&mut self) -> Result<()>;
    fn rollback(&mut self);

    fn persist(&mut self, log: &[Change], forward: bool) -> Result<()>;
    fn set_setting(&mut self, key: &str, value: Option<&str>) -> Result<()>;

    /// Adds an edit, which ends the chance to redo what was undone.
    fn add_history(&mut self, source: &str, label: &str, changes: &str, group: Option<&str>) -> Result<()>;
    /// The edit to redo (`forward`) or undo next.
    fn next_history(&mut self, forward: bool) -> Result<Option<Past>>;
    fn mark_undone(&mut self, id: i64, undone: bool) -> Result<()>;

    fn log_console(&mut self, tab: i64, source: &str, input: &str, output: &str, ok: bool) -> Result<()>;
    fn clear_console(&mut self, tab: i64) -> Result<()>;
    fn console(&self, tab: i64, last: u32) -> Result<Vec<ConsoleLine>>;
    /// The highest tab number with console lines, or 0. Lines of a deleted tab stay, because undo
    /// may bring it back.
    fn last_console_tab(&self) -> Result<i64>;

    /// What to save, for a store that someone else keeps.
    fn take_changes(&mut self) -> Vec<(String, Option<String>)> {
        vec![]
    }
}

/// Keeps everything as text entries in memory, and lists which of them changed so that the
/// browser can save them. Keys start with the kind of entry:
///
/// - `t/ID` a tab, `c/TAB/ROW/COL` a cell, `w/TAB/COL` a column width
/// - `f/KEY` a function, `s/KEY` a setting
/// - `h/ID` an edit, starting with 1 when it is undone or 0, and `l/ID` a console line
#[derive(Default)]
pub struct Memory {
    entries: BTreeMap<String, String>,
    /// Old values from the current transaction, to put back if it fails.
    journal: Vec<(String, Option<String>)>,
    dirty: BTreeSet<String>,
}

fn json<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}
fn parse<'a, T: Deserialize<'a>>(s: &'a str) -> Result<T> {
    serde_json::from_str(s).map_err(|e| format!("The saved data could not be read: {e}"))
}
/// Padded so that the text order is the number order.
fn numbered(kind: &str, id: i64) -> String {
    format!("{kind}/{id:012}")
}

impl Memory {
    pub fn new(entries: Vec<(String, String)>) -> Memory {
        let mut m = Memory { entries: entries.into_iter().collect(), ..Memory::default() };
        if m.kind("t").next().is_none() {
            m.put("t/1".into(), Some(r#"{"name":"Sheet1","pos":1.0}"#.into()));
        }
        m.adopt_lines();
        m.journal.clear();
        m
    }

    /// Gives console lines from before each tab had its own to the tab shown last.
    fn adopt_lines(&mut self) {
        let old: Vec<(String, ConsoleLine)> = self
            .lines()
            .filter_map(|(k, l)| l.filter(|l| l.tab == 0).map(|l| (format!("l/{k}"), l)))
            .collect();
        if old.is_empty() {
            return;
        }
        let shown = self.entries.get("s/active_tab").filter(|t| self.entries.contains_key(&format!("t/{t}")));
        let Some(tab) = shown.map(String::as_str).or(self.kind("t").next().map(|(k, _)| k)).and_then(|t| t.parse().ok()) else { return };
        for (k, l) in old {
            self.put(k, json(&ConsoleLine { tab, ..l }).ok());
        }
    }

    /// Console lines of every tab, with the rest of their key. None is an empty marker.
    fn lines(&self) -> impl DoubleEndedIterator<Item = (&str, Option<ConsoleLine>)> {
        self.kind("l").map(|(k, v)| (k, parse(v).ok()))
    }

    fn put(&mut self, key: String, value: Option<String>) {
        let old = match value {
            Some(v) => self.entries.insert(key.clone(), v),
            None => self.entries.remove(&key),
        };
        self.dirty.insert(key.clone());
        self.journal.push((key, old));
    }

    /// Entries of one kind, in order, with the rest of their key.
    fn kind<'a>(&'a self, kind: &'a str) -> impl DoubleEndedIterator<Item = (&'a str, &'a str)> {
        // "0" is the character after "/".
        self.entries.range(format!("{kind}/")..format!("{kind}0")).map(|(k, v)| (&k[kind.len() + 1..], v.as_str()))
    }

    fn next_id(&self, kind: &str) -> i64 {
        self.kind(kind).next_back().and_then(|(k, _)| k.parse::<i64>().ok()).unwrap_or(0) + 1
    }

    /// Adds a numbered entry and drops those past the limit.
    fn append(&mut self, kind: &str, limit: i64, value: impl FnOnce(i64) -> Result<String>) -> Result<()> {
        let id = self.next_id(kind);
        let old: Vec<String> = self
            .kind(kind)
            .take_while(|(k, _)| k.parse::<i64>().is_ok_and(|k| k <= id - limit))
            .map(|(k, _)| format!("{kind}/{k}"))
            .collect();
        for k in old {
            self.put(k, None);
        }
        self.put(numbered(kind, id), Some(value(id)?));
        Ok(())
    }
}

impl Store for Memory {
    fn changed(&mut self) -> Result<bool> {
        Ok(false)
    }

    fn load(&mut self) -> Result<Saved> {
        let part = |s: Option<&str>| s.and_then(|s| s.parse::<u32>().ok()).ok_or("The saved data has a damaged entry");
        let mut tabs = BTreeMap::new();
        for (id, v) in self.kind("t") {
            let id = id.parse::<i64>().map_err(|e| e.to_string())?;
            tabs.insert(id, Tab { id, meta: parse::<TabMeta>(v)?, cells: BTreeMap::new(), widths: BTreeMap::new() });
        }
        for (k, v) in self.kind("c") {
            let mut p = k.split('/');
            if let Some(t) = p.next().and_then(|t| tabs.get_mut(&t.parse().ok()?)) {
                t.cells.insert((part(p.next())?, part(p.next())?), parse::<Cell>(v)?);
            }
        }
        for (k, v) in self.kind("w") {
            let mut p = k.split('/');
            if let Some(t) = p.next().and_then(|t| tabs.get_mut(&t.parse().ok()?)) {
                t.widths.insert(part(p.next())?, parse(v)?);
            }
        }
        Ok(Saved {
            tabs: tabs.into_values().collect(),
            funcs: self.kind("f").map(|(k, v)| Ok((k.to_string(), parse(v)?))).collect::<Result<_>>()?,
            settings: self.kind("s").map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        })
    }

    fn begin(&mut self) -> Result<()> {
        self.journal.clear();
        Ok(())
    }
    fn commit(&mut self) -> Result<()> {
        self.journal.clear();
        Ok(())
    }
    fn rollback(&mut self) {
        while let Some((k, old)) = self.journal.pop() {
            match old {
                Some(v) => self.entries.insert(k, v),
                None => self.entries.remove(&k),
            };
        }
    }

    fn persist(&mut self, log: &[Change], forward: bool) -> Result<()> {
        fn text<T: Serialize>(before: &Option<T>, after: &Option<T>, forward: bool) -> Result<Option<String>> {
            if forward { after } else { before }.as_ref().map(json).transpose()
        }
        for c in log {
            let (key, value) = match c {
                Change::Cell { tab, row, col, before, after } => (format!("c/{tab}/{row}/{col}"), text(before, after, forward)?),
                Change::Tab { id, before, after } => (format!("t/{id}"), text(before, after, forward)?),
                Change::Width { tab, col, before, after } => (format!("w/{tab}/{col}"), text(before, after, forward)?),
                Change::Func { key, before, after } => (format!("f/{key}"), text(before, after, forward)?),
            };
            self.put(key, value);
        }
        Ok(())
    }

    fn set_setting(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        self.put(format!("s/{key}"), value.map(Into::into));
        Ok(())
    }

    fn add_history(&mut self, source: &str, label: &str, changes: &str, group: Option<&str>) -> Result<()> {
        let undone: Vec<String> = self.kind("h").rev().take_while(|(_, v)| v.starts_with('1')).map(|(k, _)| format!("h/{k}")).collect();
        for k in undone {
            self.put(k, None);
        }
        let past = Past { id: 0, source: source.into(), label: label.into(), changes: changes.into(), group: group.map(Into::into) };
        self.append("h", HISTORY_LIMIT, |_| Ok(format!("0{}", json(&past)?)))
    }

    fn next_history(&mut self, forward: bool) -> Result<Option<Past>> {
        // Undone edits are always the newest ones.
        let undone = self.kind("h").rev().take_while(|(_, v)| v.starts_with('1'));
        let found = if forward { undone.last() } else { self.kind("h").rev().find(|(_, v)| v.starts_with('0')) };
        found.map(|(k, v)| Ok(Past { id: k.parse().map_err(|_| "The undo history is damaged")?, ..parse(&v[1..])? })).transpose()
    }

    fn mark_undone(&mut self, id: i64, undone: bool) -> Result<()> {
        let key = numbered("h", id);
        if let Some(v) = self.entries.get(&key) {
            let v = format!("{}{}", u8::from(undone), &v[1..]);
            self.put(key, Some(v));
        }
        Ok(())
    }

    fn log_console(&mut self, tab: i64, source: &str, input: &str, output: &str, ok: bool) -> Result<()> {
        let id = self.next_id("l");
        let line = ConsoleLine { id, tab, source: source.into(), input: input.into(), output: output.into(), ok };
        self.put(numbered("l", id), Some(json(&line)?));
        let old: Vec<String> = self
            .lines()
            .rev()
            .filter(|(_, l)| l.as_ref().is_some_and(|l| l.tab == tab))
            .skip(CONSOLE_LIMIT as usize)
            .map(|(k, _)| format!("l/{k}"))
            .collect();
        for k in old {
            self.put(k, None);
        }
        Ok(())
    }

    fn clear_console(&mut self, tab: i64) -> Result<()> {
        let last = self.next_id("l") - 1;
        let gone: Vec<String> = self.lines().filter(|(_, l)| l.as_ref().is_none_or(|l| l.tab == tab)).map(|(k, _)| format!("l/{k}")).collect();
        for k in gone {
            // The last one stays as an empty marker, so that numbers are never used twice.
            let marker = (k == numbered("l", last)).then(String::new);
            self.put(k, marker);
        }
        Ok(())
    }

    fn console(&self, tab: i64, last: u32) -> Result<Vec<ConsoleLine>> {
        let mut lines: Vec<_> = self.lines().rev().filter_map(|(_, l)| l).filter(|l| l.tab == tab).take(last as usize).collect();
        lines.reverse();
        Ok(lines)
    }

    fn last_console_tab(&self) -> Result<i64> {
        Ok(self.lines().filter_map(|(_, l)| l).map(|l| l.tab).max().unwrap_or(0))
    }

    fn take_changes(&mut self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut self.dirty).into_iter().map(|k| { let v = self.entries.get(&k).cloned(); (k, v) }).collect()
    }
}
