//! The workbook: tabs of cells kept in memory and saved to a [`Store`] on every change.
//!
//! The app and the command line tool may have the same data open. Each write happens in a
//! transaction that first reloads if the other side changed anything, so neither overwrites
//! the other, and undo history is shared.

use crate::date;
use crate::eval::Eval;
use crate::functions;
use crate::parser::{self, Options, Parsed, RefNode, MAX_COL, MAX_ROW};
use crate::units::Rates;
use crate::value::{CalcError, Value};
use crate::store::{Memory, Past, Store};
use serde::{Deserialize, Serialize};
use std::cell::{Cell as Slot, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type Result<T> = std::result::Result<T, String>;

pub const COLORS: [&str; 9] =
    ["red", "orange", "yellow", "green", "teal", "blue", "purple", "pink", "gray"];
const MAX_INPUT: usize = 50_000;
/// Keeps one edit from filling memory, for example coloring a million rows.
const MAX_CELLS_PER_EDIT: u64 = 500_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Cell {
    #[serde(default)]
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabMeta {
    pub name: String,
    pub pos: f64,
}

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: i64,
    pub meta: TabMeta,
    pub cells: BTreeMap<(u32, u32), Cell>,
    pub widths: BTreeMap<u32, f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Func {
    pub name: String,
    pub params: String,
    pub body: String,
}

/// One reversible step. An edit is a list of these.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Change {
    Cell { tab: i64, row: u32, col: u32, before: Option<Cell>, after: Option<Cell> },
    Tab { id: i64, before: Option<TabMeta>, after: Option<TabMeta> },
    Width { tab: i64, col: u32, before: Option<f64>, after: Option<f64> },
    Func { key: String, before: Option<Func>, after: Option<Func> },
}

const APP: &str = "quick-calc";
const NOT_OURS: &str = "This is not a Quick Calc file, or it is damaged";

/// A workbook as an exported file, with cells by name such as A1.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Copy {
    app: String,
    version: u32,
    tabs: Vec<TabCopy>,
    #[serde(default)]
    functions: Vec<Func>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct TabCopy {
    name: String,
    #[serde(default)]
    cells: BTreeMap<String, Cell>,
    #[serde(default)]
    widths: BTreeMap<String, f64>,
}

/// An inclusive block of cells.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub r0: u32,
    pub c0: u32,
    pub r1: u32,
    pub c1: u32,
}

impl Rect {
    pub fn cell(r: u32, c: u32) -> Rect {
        Rect { r0: r, c0: c, r1: r, c1: c }
    }
    pub fn count(&self) -> u64 {
        u64::from(self.r1 - self.r0 + 1) * u64::from(self.c1 - self.c0 + 1)
    }
    pub fn name(&self) -> String {
        let a = parser::cell_name(self.r0, self.c0);
        if self.count() == 1 { a } else { format!("{a}:{}", parser::cell_name(self.r1, self.c1)) }
    }
    fn iter(self) -> impl Iterator<Item = (u32, u32)> {
        (self.r0..=self.r1).flat_map(move |r| (self.c0..=self.c1).map(move |c| (r, c)))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetCell {
    pub row: u32,
    pub col: u32,
    pub input: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    Set { tab: i64, cells: Vec<SetCell> },
    /// Puts one input in every cell, adjusting references as if copied from the first.
    Fill { tab: i64, rect: Rect, input: String },
    /// Copies the first row down (or the first column across, for a single row).
    FillDown { tab: i64, rect: Rect },
    Clear { tab: i64, rect: Rect, #[serde(default)] color: bool },
    Color { tab: i64, rect: Rect, color: Option<String> },
    Paste {
        tab: i64,
        row: u32,
        col: u32,
        cells: Vec<Vec<Cell>>,
        /// Where the block was copied from, so that relative references can move with it.
        origin: Option<(u32, u32)>,
        /// Make room with new rows first.
        #[serde(default)]
        insert: bool,
        /// Repeat the block to cover this many rows and columns.
        #[serde(default)]
        cover: Option<(u32, u32)>,
    },
    Insert { tab: i64, rows: bool, at: u32, count: u32 },
    Delete { tab: i64, rows: bool, at: u32, count: u32 },
    NewTab { name: Option<String> },
    DeleteTab { tab: i64 },
    RenameTab { tab: i64, name: String },
    MoveTab { tab: i64, by: i32 },
    Width { tab: i64, col: u32, width: Option<f64> },
    Define { name: String, params: String, body: String },
    Undefine { name: String },
    /// Swaps the whole workbook for another.
    Replace { copy: Copy },
}

/// What a cell's input turned out to be.
#[derive(Debug)]
pub enum Content {
    Text(String),
    Formula(Parsed),
    Bad(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CellView {
    pub row: u32,
    pub col: u32,
    pub input: String,
    pub display: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    /// Explains an error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsoleLine {
    pub id: i64,
    /// The tab whose console it is in. Browsers have saved lines from before there was one.
    #[serde(default)]
    pub tab: i64,
    pub source: String,
    pub input: String,
    pub output: String,
    pub ok: bool,
}

/// Where an undo or redo happened, so that the cursor can go there.
#[derive(Clone, Debug, Serialize)]
pub struct Undone {
    pub label: String,
    pub source: String,
    pub at: Option<(i64, u32, u32)>,
}

/// How many expressions may be computed inside each other before further cells are put off.
const MAX_LEVEL: u32 = 150;

fn circular() -> Value {
    Value::Err(CalcError { code: "#CIRC!", msg: "This formula depends on itself".into() })
}

/// Runs `f` with enough stack for a deeply nested formula.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn with_stack<T>(f: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(512 * 1024, 4 * 1024 * 1024, f)
}
/// A browser's stack cannot grow. The limits on nesting keep within it.
#[cfg(target_arch = "wasm32")]
pub(crate) fn with_stack<T>(f: impl FnOnce() -> T) -> T {
    f()
}

pub struct Book {
    store: Box<dyn Store>,
    /// Edits made in a row under the same group undo and redo as one step.
    pub group: Option<String>,
    pub tabs: Vec<Tab>,
    pub funcs: BTreeMap<String, Func>,
    settings: BTreeMap<String, String>,
    rates: Rates,
    date_format: String,
    contents: RefCell<HashMap<String, Arc<Content>>>,
    /// None marks a cell that is being computed, which is how loops are noticed.
    values: RefCell<HashMap<(i64, u32, u32), Option<Value>>>,
    extents: RefCell<HashMap<i64, (u32, u32)>>,
    /// How many cells are being computed inside each other.
    depth: Slot<u32>,
    /// How many expressions are, which is what uses the stack.
    pub(crate) level: Slot<u32>,
    /// A cell that was put off for being too deep.
    deep: RefCell<Vec<(i64, u32, u32)>>,
    day: f64,
}

/// The default file. It is in the home folder rather than AppData because Windows gives
/// packaged apps (which may launch the command line tool) a private copy of AppData.
#[cfg(not(target_arch = "wasm32"))]
pub fn default_path() -> PathBuf {
    if let Some(p) = std::env::var_os("QCALC_DB") {
        return p.into();
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).unwrap_or_default();
    Path::new(&home).join(".quick-calc").join("quick-calc.db")
}

impl Book {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(path: &Path) -> Result<Book> {
        Book::with(Box::new(crate::sqlite::Sqlite::open(path)?), date::system_pattern())
    }

    /// A workbook kept by someone else, such as a browser: it starts from these saved entries,
    /// and [`Book::take_changes`] says what to save after each call.
    pub fn from_entries(entries: Vec<(String, String)>, date_format: &str) -> Result<Book> {
        Book::with(Box::new(Memory::new(entries)), date_format)
    }

    fn with(store: Box<dyn Store>, date_format: &str) -> Result<Book> {
        let mut book = Book {
            store,
            group: None,
            tabs: vec![],
            funcs: BTreeMap::new(),
            settings: BTreeMap::new(),
            rates: Rates::new(),
            date_format: date_format.into(),
            contents: RefCell::default(),
            values: RefCell::default(),
            extents: RefCell::default(),
            depth: Slot::new(0),
            level: Slot::new(0),
            deep: RefCell::default(),
            day: date::today(),
        };
        book.reload()?;
        Ok(book)
    }

    /// Entries to save (or, without a value, to delete) since the last call.
    pub fn take_changes(&mut self) -> Vec<(String, Option<String>)> {
        self.store.take_changes()
    }

    /// Picks up changes made by another process, or a new day. True when anything changed.
    pub fn refresh(&mut self) -> Result<bool> {
        if self.store.changed()? {
            self.reload()?;
            return Ok(true);
        }
        if self.day != date::today() {
            self.recompute();
            return Ok(true);
        }
        Ok(false)
    }

    fn reload(&mut self) -> Result<()> {
        let saved = self.store.load()?;
        self.tabs = saved.tabs;
        self.tabs.sort_by(|a, b| a.meta.pos.total_cmp(&b.meta.pos));
        self.rates = saved.settings.get("rates").and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        if self.funcs != saved.funcs {
            self.funcs = saved.funcs;
            self.contents.borrow_mut().clear();
        }
        self.settings = saved.settings;
        self.recompute();
        Ok(())
    }

    /// The whole workbook as a file to keep or give to someone.
    pub fn export(&self) -> String {
        let tabs = self.tabs.iter().map(|t| TabCopy {
            name: t.meta.name.clone(),
            cells: t.cells.iter().map(|((r, c), x)| (parser::cell_name(*r, *c), x.clone())).collect(),
            widths: t.widths.iter().map(|(c, w)| (parser::col_name(*c), *w)).collect(),
        });
        let copy = Copy { app: APP.into(), version: 1, tabs: tabs.collect(), functions: self.funcs.values().cloned().collect() };
        serde_json::to_string_pretty(&copy).unwrap_or_default()
    }

    /// Replaces everything with an exported file, as one step that can be undone.
    pub fn import(&mut self, source: &str, text: &str) -> Result<()> {
        let copy: Copy = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| NOT_OURS)?;
        if copy.app != APP || copy.tabs.is_empty() {
            return Err(NOT_OURS.into());
        }
        if copy.version > 1 {
            return Err("This file is from a newer version of Quick Calc".into());
        }
        self.edit(source, "open a file", Edit::Replace { copy }).map(|_| ())
    }

    fn replace(&mut self, copy: Copy, log: &mut Vec<Change>) -> Result<()> {
        for t in self.tabs.clone() {
            self.remove_tab(t, log);
        }
        for (key, f) in self.funcs.clone() {
            self.record(Change::Func { key, before: Some(f), after: None }, log);
        }
        for f in copy.functions {
            self.apply(Edit::Define { name: f.name, params: f.params, body: f.body }, log)?;
        }
        // Undo keeps the old tabs' numbers, so the new ones need others.
        let first = log.iter().filter_map(|c| if let Change::Tab { id, .. } = c { Some(*id) } else { None }).max().unwrap_or(0).max(self.store.last_console_tab()?) + 1;
        let place = |name: &str| -> Option<(u32, u32)> {
            let at = name.find(|c: char| c.is_ascii_digit())?;
            Some((name[at..].parse::<u32>().ok()?.checked_sub(1)?, parser::col_number(&name[..at])?))
        };
        for (i, t) in copy.tabs.into_iter().enumerate() {
            let (id, name) = (first + i as i64, self.check_name(&t.name, None)?);
            self.record(Change::Tab { id, before: None, after: Some(TabMeta { name, pos: i as f64 + 1.0 }) }, log);
            for (at, cell) in t.cells {
                let (row, col) = place(&at).ok_or_else(|| format!("This file has a damaged cell: {at}"))?;
                let bg = cell.bg.as_deref().map(parse_color).transpose()?.flatten();
                let input = self.normalize(&cell.input)?;
                self.put(id, row, col, Cell { input, bg }, log)?;
            }
            for (col, w) in t.widths {
                let col = parser::col_number(&col).ok_or_else(|| format!("This file has a damaged column: {col}"))?;
                self.apply(Edit::Width { tab: id, col, width: Some(w) }, log)?;
            }
        }
        Ok(())
    }

    fn remove_tab(&mut self, t: Tab, log: &mut Vec<Change>) {
        let tab = t.id;
        for ((row, col), cell) in t.cells {
            self.record(Change::Cell { tab, row, col, before: Some(cell), after: None }, log);
        }
        for (col, w) in t.widths {
            self.record(Change::Width { tab, col, before: Some(w), after: None }, log);
        }
        self.record(Change::Tab { id: tab, before: Some(t.meta), after: None }, log);
    }

    fn recompute(&mut self) {
        self.values.borrow_mut().clear();
        self.extents.borrow_mut().clear();
        self.day = date::today();
        if self.contents.borrow().len() > 200_000 {
            self.contents.borrow_mut().clear();
        }
    }

    /// Runs `f` holding the file's write lock, on up-to-date data. Undoes everything on error.
    fn write<T>(&mut self, f: impl FnOnce(&mut Book) -> Result<T>) -> Result<T> {
        self.store.begin()?;
        let result = (|| {
            if self.store.changed()? {
                self.reload()?;
            }
            f(self)
        })();
        match result {
            Ok(v) => {
                if let Err(e) = self.store.commit() {
                    self.store.rollback();
                    self.reload()?;
                    return Err(e);
                }
                Ok(v)
            }
            Err(e) => {
                self.store.rollback();
                self.reload()?;
                Err(e)
            }
        }
    }

    // ------------------------------------------------------------ reading

    pub fn rates(&self) -> &Rates {
        &self.rates
    }
    pub fn date_format(&self) -> &str {
        &self.date_format
    }
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }
    pub fn tab(&self, id: i64) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == id)
    }
    pub fn tab_named(&self, name: &str) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.meta.name.eq_ignore_ascii_case(name))
    }
    /// The tab last shown in the app, which commands use unless told otherwise.
    pub fn active_tab(&self) -> i64 {
        self.setting("active_tab")
            .and_then(|s| s.parse().ok())
            .filter(|id| self.tab(*id).is_some())
            .unwrap_or(self.tabs[0].id)
    }
    pub fn function(&self, name: &str) -> Option<(&str, &str)> {
        self.funcs.get(&name.to_lowercase()).map(|f| (f.params.as_str(), f.body.as_str()))
    }

    /// Rows and columns up to the last cell with content.
    pub fn extent(&self, tab: i64) -> (u32, u32) {
        if let Some(e) = self.extents.borrow().get(&tab) {
            return *e;
        }
        let mut e = (0, 0);
        for ((r, c), cell) in self.tab(tab).map(|t| &t.cells).into_iter().flatten() {
            if !cell.input.is_empty() {
                e = (e.0.max(r + 1), e.1.max(c + 1));
            }
        }
        self.extents.borrow_mut().insert(tab, e);
        e
    }

    fn parse(&self, src: &str, start: usize, implicit: bool) -> std::result::Result<Parsed, String> {
        let known = |n: &str| functions::is_builtin(n) || self.funcs.contains_key(&n.to_lowercase());
        parser::parse(src, start, &Options { implicit, date_pattern: &self.date_format, is_function: &known })
    }

    pub fn content(&self, input: &str) -> Arc<Content> {
        if let Some(c) = self.contents.borrow().get(input) {
            return c.clone();
        }
        let c = if let Some(text) = input.strip_prefix('\'') {
            Content::Text(text.into())
        } else if input.starts_with('=') && input.len() > 1 {
            match self.parse(input, 1, false) {
                Ok(p) => Content::Formula(p),
                Err(e) => Content::Bad(e),
            }
        } else {
            match self.parse(input, 0, true) {
                Ok(p) => Content::Formula(p),
                Err(_) => Content::Text(input.into()),
            }
        };
        let c = Arc::new(c);
        self.contents.borrow_mut().insert(input.into(), c.clone());
        c
    }

    pub fn value(&self, tab: i64, row: u32, col: u32) -> Value {
        let key = (tab, row, col);
        if self.depth.get() > 0 {
            return self.compute(key);
        }
        let v = self.compute(key);
        if self.deep.borrow().is_empty() {
            return v;
        }
        // Some cells were too deep to reach. Work those out first, from the top again, and then
        // come back, so that a chain of any length needs little stack.
        let mut waiting = vec![key];
        let mut started = HashSet::from([key]);
        waiting.append(&mut self.deep.borrow_mut());
        while let Some(k) = waiting.last().copied() {
            self.compute(k);
            let more = self.deep.take();
            if more.is_empty() {
                waiting.pop();
                continue;
            }
            started.insert(k);
            for d in more {
                if started.contains(&d) {
                    // Getting back to a cell that waits for this one is a loop.
                    self.values.borrow_mut().insert(d, Some(circular()));
                } else {
                    waiting.push(d);
                }
            }
        }
        self.compute(key)
    }

    fn compute(&self, key: (i64, u32, u32)) -> Value {
        let (tab, row, col) = key;
        let Some(cell) = self.tab(tab).and_then(|t| t.cells.get(&(row, col))) else {
            return Value::Empty;
        };
        if cell.input.is_empty() {
            return Value::Empty;
        }
        match self.values.borrow().get(&key) {
            Some(Some(v)) => return v.clone(),
            Some(None) => return circular(),
            None => {}
        }
        let content = self.content(&cell.input);
        let v = match &*content {
            Content::Text(s) => Value::Text(s.clone()),
            Content::Bad(e) => Value::Err(CalcError { code: "#ERROR!", msg: e.clone() }),
            Content::Formula(p) => {
                let depth = self.depth.get();
                if !self.deep.borrow().is_empty() {
                    // Something was put off already, so this pass has no result.
                    return Value::Empty;
                }
                if depth > 0 && self.level.get() >= MAX_LEVEL {
                    self.deep.borrow_mut().push(key);
                    return Value::Empty;
                }
                self.values.borrow_mut().insert(key, None);
                self.depth.set(depth + 1);
                let v = with_stack(|| Eval { book: self, tab, at: Some((row, col)) }.scalar(&p.expr));
                self.depth.set(depth);
                if !self.deep.borrow().is_empty() {
                    // Based on a cell that was put off, so this is not the real value yet.
                    self.values.borrow_mut().remove(&key);
                    return Value::Empty;
                }
                v.unwrap_or_else(Value::Err)
            }
        };
        self.values.borrow_mut().insert(key, Some(v.clone()));
        v
    }

    /// Reads text the way a cell would, but without looking at other cells.
    pub fn literal(&self, text: &str) -> Value {
        match &*self.content(text) {
            Content::Formula(p) if p.refs.is_empty() => {
                Eval { book: self, tab: 0, at: None }.scalar(&p.expr).unwrap_or_else(|_| Value::Text(text.into()))
            }
            _ => Value::Text(text.into()),
        }
    }

    /// Evaluates something typed into the console. Unlike a cell, `B5` alone is a reference.
    pub fn evaluate(&self, tab: i64, text: &str) -> Value {
        let text = text.trim();
        let parsed = match text.strip_prefix('=') {
            Some(body) => self.parse(body, 0, false),
            None => self.parse(text, 0, true).or_else(|_| self.parse(text, 0, false)),
        };
        match parsed {
            Ok(p) => with_stack(|| {
                Eval { book: self, tab, at: None }.eval(&p.expr).unwrap_or_else(Value::Err)
            }),
            Err(e) => Value::Err(CalcError { code: "#ERROR!", msg: e }),
        }
    }

    /// Whether typing this into a cell would calculate something.
    pub fn is_calculation(&self, input: &str) -> bool {
        !matches!(&*self.content(input), Content::Text(_))
    }

    pub fn view_cell(&self, tab: i64, row: u32, col: u32, cell: &Cell) -> CellView {
        let v = self.value(tab, row, col);
        CellView {
            row,
            col,
            input: cell.input.clone(),
            display: v.display(&self.date_format),
            kind: v.kind(),
            bg: cell.bg.clone(),
            note: if let Value::Err(e) = v { Some(e.msg) } else { None },
        }
    }

    /// Everything in a tab, or in part of it, ready to draw.
    pub fn view(&self, tab: i64, rect: Option<Rect>) -> Vec<CellView> {
        let Some(t) = self.tab(tab) else { return vec![] };
        let r = rect.unwrap_or(Rect { r0: 0, c0: 0, r1: MAX_ROW, c1: MAX_COL });
        t.cells
            .range((r.r0, 0)..=(r.r1, u32::MAX))
            .filter(|((_, c), _)| (r.c0..=r.c1).contains(c))
            .map(|((row, col), cell)| self.view_cell(tab, *row, *col, cell))
            .collect()
    }

    /// Cells with full-precision values, for agents and scripts.
    pub fn cells_json(&self, tab: i64, rect: Rect) -> serde_json::Value {
        use serde_json::json;
        let name = self.tab(tab).map(|t| t.meta.name.clone());
        let cells: Vec<_> = self
            .view(tab, Some(rect))
            .into_iter()
            .map(|v| {
                let value = self.value(tab, v.row, v.col);
                let mut o = json!({
                    "cell": parser::cell_name(v.row, v.col),
                    "input": v.input,
                    "value": value.to_json(),
                    "display": v.display,
                    "type": v.kind,
                });
                if let Value::Num(n, u) = &value {
                    if !u.is_none() {
                        o["unit"] = json!(u.label(*n));
                    }
                }
                if let Some(bg) = v.bg {
                    o["color"] = json!(bg);
                }
                if let Some(e) = v.note {
                    o["error"] = json!(e);
                }
                o
            })
            .collect();
        json!({ "tab": name, "range": rect.name(), "cells": cells })
    }

    // ------------------------------------------------------------ editing

    /// Applies an edit, saves it, and records it for undo. Returns false if nothing changed.
    pub fn edit(&mut self, source: &str, label: &str, edit: Edit) -> Result<bool> {
        self.edit_all(source, label, vec![edit])
    }

    /// Several edits that undo as one.
    pub fn edit_all(&mut self, source: &str, label: &str, edits: Vec<Edit>) -> Result<bool> {
        self.write(|b| {
            let mut log = vec![];
            for e in edits {
                b.apply(e, &mut log)?;
            }
            if log.is_empty() {
                return Ok(false);
            }
            b.store.persist(&log, true)?;
            let json = serde_json::to_string(&log).map_err(|e| e.to_string())?;
            let group = b.group.clone();
            b.store.add_history(source, label, &json, group.as_deref())?;
            b.recompute();
            Ok(true)
        })
    }

    pub fn undo(&mut self) -> Result<Option<Undone>> {
        self.step(false)
    }

    pub fn redo(&mut self) -> Result<Option<Undone>> {
        self.step(true)
    }

    /// Undoes or redoes the next change, along with the rest of its group.
    fn step(&mut self, forward: bool) -> Result<Option<Undone>> {
        self.write(|b| {
            let mut done: Option<Undone> = None;
            let mut group = None;
            let mut count = 0;
            while let Some(Past { id, source, label, changes, group: grp }) = b.store.next_history(forward)? {
                if count > 0 && (grp.is_none() || grp != group) {
                    break;
                }
                let mut log: Vec<Change> = serde_json::from_str(&changes).map_err(|e| e.to_string())?;
                if !forward {
                    log.reverse();
                }
                for c in &log {
                    b.replay(c, forward);
                }
                b.store.persist(&log, forward)?;
                b.store.mark_undone(id, !forward)?;
                let at = log
                    .iter()
                    .filter_map(|c| match c {
                        Change::Cell { tab, row, col, .. } => Some((*tab, *row, *col)),
                        _ => None,
                    })
                    .min()
                    .or(done.and_then(|d| d.at));
                count += 1;
                group = grp;
                let label = if count > 1 { format!("{count} changes by {source}") } else { label };
                done = Some(Undone { label, source, at });
            }
            b.tabs.sort_by(|a, b| a.meta.pos.total_cmp(&b.meta.pos));
            b.recompute();
            Ok(done)
        })
    }

    /// Repeats a recorded change in memory.
    fn replay(&mut self, c: &Change, forward: bool) {
        match c.clone() {
            Change::Cell { tab, row, col, before, after } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                    match if forward { after } else { before } {
                        Some(cell) => t.cells.insert((row, col), cell),
                        None => t.cells.remove(&(row, col)),
                    };
                }
            }
            Change::Tab { id, before, after } => match if forward { after } else { before } {
                None => self.tabs.retain(|t| t.id != id),
                Some(meta) => match self.tabs.iter_mut().find(|t| t.id == id) {
                    Some(t) => t.meta = meta,
                    None => self.tabs.push(Tab { id, meta, cells: BTreeMap::new(), widths: BTreeMap::new() }),
                },
            },
            Change::Width { tab, col, before, after } => {
                if let Some(t) = self.tabs.iter_mut().find(|t| t.id == tab) {
                    match if forward { after } else { before } {
                        Some(w) => t.widths.insert(col, w),
                        None => t.widths.remove(&col),
                    };
                }
            }
            Change::Func { key, before, after } => {
                match if forward { after } else { before } {
                    Some(f) => self.funcs.insert(key, f),
                    None => self.funcs.remove(&key),
                };
                self.contents.borrow_mut().clear();
            }
        }
    }

    fn record(&mut self, c: Change, log: &mut Vec<Change>) {
        self.replay(&c, true);
        log.push(c);
    }

    /// Changes one cell in memory and notes it. A cell with nothing in it is removed.
    fn put(&mut self, tab: i64, row: u32, col: u32, cell: Cell, log: &mut Vec<Change>) -> Result<()> {
        if row > MAX_ROW || col > MAX_COL {
            return Err("That is past the edge of the sheet".into());
        }
        let after = (!cell.input.is_empty() || cell.bg.is_some()).then_some(cell);
        let before = self.need(tab)?.cells.get(&(row, col)).cloned();
        if before != after {
            self.record(Change::Cell { tab, row, col, before, after }, log);
        }
        Ok(())
    }

    fn need(&self, tab: i64) -> Result<&Tab> {
        self.tab(tab).ok_or_else(|| "That tab no longer exists".into())
    }

    fn cell(&self, tab: i64, row: u32, col: u32) -> Cell {
        self.tab(tab).and_then(|t| t.cells.get(&(row, col))).cloned().unwrap_or_default()
    }

    /// Tidies typed input. Dates like 3/4/2027 are stored as 2027-04-03, so that they keep
    /// their meaning if the region setting changes.
    fn normalize(&self, input: &str) -> Result<String> {
        if input.len() > MAX_INPUT {
            return Err("That is too long for one cell".into());
        }
        let mut s = input.replace("\r\n", " ").replace(['\n', '\r', '\t'], " ");
        if s.trim().is_empty() {
            return Ok(String::new());
        }
        if let Content::Formula(p) = &*self.content(&s) {
            for (span, d) in p.local_dates.iter().rev() {
                s.replace_range(span.clone(), &date::to_iso(*d));
            }
        }
        Ok(s)
    }

    fn apply(&mut self, edit: Edit, log: &mut Vec<Change>) -> Result<()> {
        let limit = |n: u64| if n > MAX_CELLS_PER_EDIT { Err("That is too many cells at once".to_string()) } else { Ok(()) };
        match edit {
            Edit::Set { tab, cells } => {
                for c in cells {
                    let cell = Cell { input: self.normalize(&c.input)?, ..self.cell(tab, c.row, c.col) };
                    self.put(tab, c.row, c.col, cell, log)?;
                }
            }
            Edit::Fill { tab, rect, input } => {
                limit(rect.count())?;
                let input = self.normalize(&input)?;
                for (r, c) in rect.iter() {
                    let moved = self.shifted(&input, i64::from(r - rect.r0), i64::from(c - rect.c0));
                    self.put(tab, r, c, Cell { input: moved, ..self.cell(tab, r, c) }, log)?;
                }
            }
            Edit::FillDown { tab, rect } => {
                limit(rect.count())?;
                let across = rect.r0 == rect.r1;
                for (r, c) in rect.iter() {
                    let (fr, fc) = if across { (r, rect.c0) } else { (rect.r0, c) };
                    let from = self.cell(tab, fr, fc);
                    let input = self.shifted(&from.input, i64::from(r - fr), i64::from(c - fc));
                    self.put(tab, r, c, Cell { input, bg: from.bg }, log)?;
                }
            }
            Edit::Clear { tab, rect, color } => {
                for (r, c) in self.filled(tab, rect)? {
                    let bg = if color { None } else { self.cell(tab, r, c).bg };
                    self.put(tab, r, c, Cell { input: String::new(), bg }, log)?;
                }
            }
            Edit::Color { tab, rect, color } => {
                let color = color.map(|c| parse_color(&c)).transpose()?.flatten();
                let at: Vec<_> = if color.is_none() {
                    self.filled(tab, rect)?
                } else {
                    limit(rect.count())?;
                    rect.iter().collect()
                };
                for (r, c) in at {
                    self.put(tab, r, c, Cell { bg: color.clone(), ..self.cell(tab, r, c) }, log)?;
                }
            }
            Edit::Paste { tab, row, col, cells, origin, insert, cover } => {
                let (h, w) = (cells.len() as u32, cells.iter().map(Vec::len).max().unwrap_or(0) as u32);
                if h == 0 || w == 0 {
                    return Ok(());
                }
                if insert {
                    self.shift(tab, true, row, i64::from(h), log)?;
                }
                // Repeat the block only when it fits the target a whole number of times.
                let (th, tw) = cover.filter(|(a, b)| a % h == 0 && b % w == 0).unwrap_or((h, w));
                limit(u64::from(th) * u64::from(tw))?;
                for r in 0..th {
                    for c in 0..tw {
                        let Some(src) = cells[(r % h) as usize].get((c % w) as usize) else { continue };
                        let mut input = self.normalize(&src.input)?;
                        if let Some((or, oc)) = origin {
                            let dr = i64::from(row + r) - i64::from(or + r % h);
                            let dc = i64::from(col + c) - i64::from(oc + c % w);
                            input = self.shifted(&input, dr, dc);
                        }
                        let bg = src.bg.as_deref().map(parse_color).transpose()?.flatten();
                        self.put(tab, row + r, col + c, Cell { input, bg }, log)?;
                    }
                }
            }
            Edit::Insert { tab, rows, at, count } => self.shift(tab, rows, at, i64::from(count), log)?,
            Edit::Delete { tab, rows, at, count } => self.shift(tab, rows, at, -i64::from(count), log)?,
            Edit::NewTab { name } => {
                let name = match name {
                    Some(n) => self.check_name(&n, None)?,
                    None => (1..).map(|i| format!("Sheet{i}")).find(|n| self.tab_named(n).is_none()).unwrap(),
                };
                // A deleted tab's console stays for undo, so its number is not used again.
                let id = self.tabs.iter().map(|t| t.id).max().unwrap_or(0).max(self.store.last_console_tab()?) + 1;
                let pos = self.tabs.iter().map(|t| t.meta.pos).fold(0.0, f64::max) + 1.0;
                self.record(Change::Tab { id, before: None, after: Some(TabMeta { name, pos }) }, log);
            }
            Edit::DeleteTab { tab } => {
                let t = self.need(tab)?.clone();
                if self.tabs.len() == 1 {
                    return Err("The last tab cannot be deleted".into());
                }
                self.remove_tab(t, log);
            }
            Edit::Replace { copy } => self.replace(copy, log)?,
            Edit::RenameTab { tab, name } => {
                let old = self.need(tab)?.meta.clone();
                let name = self.check_name(&name, Some(tab))?;
                if name == old.name {
                    return Ok(());
                }
                self.record(Change::Tab { id: tab, before: Some(old.clone()), after: Some(TabMeta { name: name.clone(), ..old.clone() }) }, log);
                self.rewrite_all(log, |_, r| {
                    let hit = r.sheet.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(&old.name));
                    hit.then(|| Some(RefNode { sheet: Some(name.clone()), ..r.clone() }))
                })?;
            }
            Edit::MoveTab { tab, by } => {
                let mut order: Vec<i64> = self.tabs.iter().map(|t| t.id).collect();
                let from = order.iter().position(|t| *t == tab).ok_or("That tab no longer exists")?;
                let to = (from as i64 + i64::from(by)).clamp(0, order.len() as i64 - 1) as usize;
                order.remove(from);
                order.insert(to, tab);
                for (i, id) in order.into_iter().enumerate() {
                    let before = self.need(id)?.meta.clone();
                    let after = TabMeta { pos: i as f64 + 1.0, ..before.clone() };
                    if before != after {
                        self.record(Change::Tab { id, before: Some(before), after: Some(after) }, log);
                    }
                }
                self.tabs.sort_by(|a, b| a.meta.pos.total_cmp(&b.meta.pos));
            }
            Edit::Width { tab, col, width } => {
                let before = self.need(tab)?.widths.get(&col).copied();
                let after = width.map(|w| w.clamp(24.0, 1200.0).round());
                if before != after {
                    self.record(Change::Width { tab, col, before, after }, log);
                }
            }
            Edit::Define { name, params, body } => {
                let ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                if !ok {
                    return Err("A function name needs letters, digits or _ and starts with a letter".into());
                }
                if functions::is_builtin(&name) {
                    return Err(format!("{} is already a built-in function", name.to_uppercase()));
                }
                crate::js::check(&params, &body)?;
                let key = name.to_lowercase();
                let before = self.funcs.get(&key).cloned();
                let after = Some(Func { name, params, body });
                if before != after {
                    self.record(Change::Func { key, before, after }, log);
                }
            }
            Edit::Undefine { name } => {
                let key = name.to_lowercase();
                let before = self.funcs.get(&key).cloned().ok_or_else(|| format!("There is no function called {name}"))?;
                self.record(Change::Func { key, before: Some(before), after: None }, log);
            }
        }
        Ok(())
    }

    fn filled(&self, tab: i64, rect: Rect) -> Result<Vec<(u32, u32)>> {
        Ok(self
            .need(tab)?
            .cells
            .range((rect.r0, 0)..=(rect.r1, u32::MAX))
            .map(|(k, _)| *k)
            .filter(|(_, c)| (rect.c0..=rect.c1).contains(c))
            .collect())
    }

    fn check_name(&self, name: &str, own: Option<i64>) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 || name.contains(['\n', '\r', '\t']) {
            return Err("A tab name needs 1 to 60 characters".into());
        }
        match self.tab_named(name) {
            Some(t) if Some(t.id) != own => Err(format!("There is already a tab called {}", t.meta.name)),
            _ => Ok(name.into()),
        }
    }

    /// Inserts (positive) or deletes (negative) rows or columns, and updates every formula.
    fn shift(&mut self, tab: i64, rows: bool, at: u32, by: i64, log: &mut Vec<Change>) -> Result<()> {
        let max = i64::from(if rows { MAX_ROW } else { MAX_COL });
        if by == 0 || by.abs() > 100_000 {
            return Err("Choose between 1 and 100000".into());
        }
        // The new position, or None when it is deleted.
        let at = i64::from(at);
        let mv = move |i: u32| -> Option<i64> {
            let i = i64::from(i);
            if i < at { Some(i) } else if by < 0 && i < at - by { None } else { Some(i + by) }
        };
        let old = self.need(tab)?.cells.clone();
        let mut new = BTreeMap::new();
        for ((r, c), cell) in &old {
            let key = if rows { mv(*r).map(|r| (r, i64::from(*c))) } else { mv(*c).map(|c| (i64::from(*r), c)) };
            if let Some((r, c)) = key {
                if r.max(c) > max && (if rows { r } else { c }) > max {
                    return Err("There is data at the far edge of the sheet, so nothing can be inserted".into());
                }
                new.insert((r as u32, c as u32), cell.clone());
            }
        }
        let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
        for (row, col) in keys {
            let (before, after) = (old.get(&(row, col)).cloned(), new.get(&(row, col)).cloned());
            if before != after {
                self.record(Change::Cell { tab, row, col, before, after }, log);
            }
        }
        if !rows {
            let old = self.need(tab)?.widths.clone();
            let new: BTreeMap<u32, f64> = old.iter().filter_map(|(c, w)| mv(*c).filter(|c| *c <= max).map(|c| (c as u32, *w))).collect();
            let keys: std::collections::BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
            for col in keys {
                let (before, after) = (old.get(&col).copied(), new.get(&col).copied());
                if before != after {
                    self.record(Change::Width { tab, col, before, after }, log);
                }
            }
        }
        let name = self.need(tab)?.meta.name.clone();
        self.rewrite_all(log, |home, r| {
            let target = match &r.sheet {
                Some(s) => s.eq_ignore_ascii_case(&name),
                None => home == tab,
            };
            if !target || (rows && r.cols) {
                return None;
            }
            let mut out = r.clone();
            let get = |c: &parser::CellRef| if rows { c.row } else { c.col };
            let set = |c: &mut parser::CellRef, v: i64| if rows { c.row = v as u32 } else { c.col = v as u32 };
            let Some(b) = r.b else {
                return Some(mv(get(&r.a)).filter(|v| *v <= max).map(|v| { set(&mut out.a, v); out }));
            };
            // A range shrinks when one end is deleted, and is lost when all of it is.
            let first = mv(get(&r.a)).unwrap_or(at);
            let last = mv(get(&b)).unwrap_or(at - 1).min(max);
            if first > last {
                return Some(None);
            }
            set(&mut out.a, first);
            let mut end = b;
            set(&mut end, last);
            out.b = Some(end);
            Some(Some(out))
        })
    }

    /// Rewrites references in every formula. `f` gets the formula's tab and returns None to
    /// keep a reference, or its replacement, where an inner None is a lost reference.
    fn rewrite_all(&mut self, log: &mut Vec<Change>, f: impl Fn(i64, &RefNode) -> Option<Option<RefNode>>) -> Result<()> {
        let mut out = vec![];
        for t in &self.tabs {
            for ((row, col), cell) in &t.cells {
                if let Some(input) = self.rewrite(&cell.input, |r| f(t.id, r)) {
                    out.push((t.id, *row, *col, Cell { input, bg: cell.bg.clone() }));
                }
            }
        }
        for (tab, row, col, cell) in out {
            self.put(tab, row, col, cell, log)?;
        }
        Ok(())
    }

    fn rewrite(&self, input: &str, f: impl Fn(&RefNode) -> Option<Option<RefNode>>) -> Option<String> {
        let content = self.content(input);
        let Content::Formula(p) = &*content else { return None };
        let mut out = input.to_string();
        let mut refs: Vec<_> = p.refs.iter().collect();
        refs.sort_by_key(|(s, _)| std::cmp::Reverse(s.start));
        let mut changed = false;
        for (span, r) in refs {
            if let Some(new) = f(r) {
                let text = new.map_or("#REF!".into(), |r| r.to_string());
                if out[span.clone()] != text {
                    out.replace_range(span.clone(), &text);
                    changed = true;
                }
            }
        }
        // A formula typed without "=" that is now only "#REF!" still has to be a formula.
        if changed && !out.starts_with('=') && !self.is_calculation(&out) {
            out.insert(0, '=');
        }
        changed.then_some(out)
    }

    /// The input as it should read after being copied this many rows and columns away.
    fn shifted(&self, input: &str, dr: i64, dc: i64) -> String {
        if dr == 0 && dc == 0 {
            return input.into();
        }
        let mv = |c: &parser::CellRef, cols: bool| -> Option<parser::CellRef> {
            let row = if c.abs_row || cols { i64::from(c.row) } else { i64::from(c.row) + dr };
            let col = if c.abs_col { i64::from(c.col) } else { i64::from(c.col) + dc };
            ((0..=i64::from(MAX_ROW)).contains(&row) && (0..=i64::from(MAX_COL)).contains(&col))
                .then_some(parser::CellRef { row: row as u32, col: col as u32, ..*c })
        };
        self.rewrite(input, |r| {
            Some((|| {
                let a = mv(&r.a, r.cols)?;
                let b = match &r.b {
                    Some(b) => Some(mv(b, r.cols)?),
                    None => None,
                };
                Some(RefNode { a, b, ..r.clone() })
            })())
        })
        .unwrap_or_else(|| input.into())
    }

    // ------------------------------------------------------------ settings, rates, console

    pub fn set_setting(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        if self.setting(key) == value {
            return Ok(());
        }
        self.write(|b| {
            b.store.set_setting(key, value)?;
            match value {
                Some(v) => b.settings.insert(key.into(), v.into()),
                None => b.settings.remove(key),
            };
            Ok(())
        })
    }

    pub fn store_rates(&mut self, r: &crate::rates::Fetched) -> Result<()> {
        let json = serde_json::to_string(&r.rates).map_err(|e| e.to_string())?;
        self.set_setting("rates_date", Some(&r.updated.to_string()))?;
        self.set_setting("rates_next", Some(&r.next.to_string()))?;
        self.set_setting("rates", Some(&json))?;
        self.rates = r.rates.clone();
        self.recompute();
        Ok(())
    }

    /// The day the saved exchange rates are from, if there are any.
    pub fn rates_day(&self) -> Option<String> {
        let secs: f64 = self.setting("rates_date")?.parse().ok()?;
        Some(date::format((secs / 86400.0).floor() + 25569.0, &self.date_format))
    }

    pub fn rates_due(&self) -> bool {
        let next: u64 = self.setting("rates_next").and_then(|s| s.parse().ok()).unwrap_or(0);
        self.rates.is_empty() || crate::rates::unix_now() >= next
    }

    /// Adds a line to a tab's console, or to that of the tab on show when the tab is gone.
    pub fn log_console(&mut self, tab: i64, source: &str, input: &str, output: &str, ok: bool) -> Result<()> {
        self.write(|b| {
            let tab = if b.tab(tab).is_some() { tab } else { b.active_tab() };
            b.store.log_console(tab, source, input, output, ok)
        })
    }

    pub fn clear_console(&mut self, tab: i64) -> Result<()> {
        self.write(|b| b.store.clear_console(tab))
    }

    pub fn console(&self, tab: i64, last: u32) -> Result<Vec<ConsoleLine>> {
        self.store.console(tab, last)
    }
}

/// A named color or #rrggbb. "none" removes the color.
pub fn parse_color(s: &str) -> Result<Option<String>> {
    let c = s.trim().to_lowercase();
    if c == "none" || c.is_empty() {
        return Ok(None);
    }
    if c == "grey" {
        return Ok(Some("gray".into()));
    }
    let hex = c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.chars().all(|x| x.is_ascii_hexdigit()));
    if hex || COLORS.contains(&c.as_str()) {
        Ok(Some(c))
    } else {
        Err(format!("Unknown color {s}. Use {}, #rrggbb or none", COLORS.join(", ")))
    }
}
