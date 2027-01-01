//! What a window has to draw, as the changes since it last asked.

use crate::book::{Book, CellView, ConsoleLine, Result};
use crate::command;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Serialize)]
pub struct TabInfo {
    id: i64,
    name: String,
}

/// Everything a window needs to catch up with the workbook.
#[derive(Serialize)]
pub struct Sync {
    tabs: Vec<TabInfo>,
    tab: i64,
    full: bool,
    cells: Vec<CellView>,
    removed: Vec<(u32, u32)>,
    widths: BTreeMap<u32, f64>,
    config: BTreeMap<&'static str, String>,
    rates_day: Option<String>,
    console: Vec<ConsoleLine>,
}

/// What the window already has for the tab it shows, so that only changes are sent.
#[derive(Default)]
pub struct Screen {
    tab: i64,
    cells: HashMap<(u32, u32), CellView>,
}

impl Screen {
    pub fn sync(&mut self, book: &mut Book, tab: Option<i64>, full: bool) -> Result<Sync> {
        book.refresh()?;
        let tab = tab.filter(|t| book.tab(*t).is_some()).unwrap_or_else(|| book.active_tab());
        let full = full || tab != self.tab;
        if full {
            self.cells.clear();
            self.tab = tab;
            book.set_setting("active_tab", Some(&tab.to_string()))?;
        }
        let now: HashMap<_, _> = book.view(tab, None).into_iter().map(|c| ((c.row, c.col), c)).collect();
        let removed = self.cells.keys().filter(|k| !now.contains_key(k)).copied().collect();
        let cells = now.iter().filter(|(k, c)| self.cells.get(k) != Some(c)).map(|(_, c)| c.clone()).collect();
        self.cells = now;
        Ok(Sync {
            tabs: book.tabs.iter().map(|t| TabInfo { id: t.id, name: t.meta.name.clone() }).collect(),
            tab,
            full,
            cells,
            removed,
            widths: book.tab(tab).map(|t| t.widths.clone()).unwrap_or_default(),
            config: command::CONFIG.iter().map(|c| (c.0, command::config(book, c.0))).collect(),
            rates_day: book.rates_day(),
            console: book.console(tab, 200)?,
        })
    }
}

#[derive(Serialize)]
pub struct Peek {
    text: String,
    kind: &'static str,
}

/// The result of an unfinished line, for the live preview.
pub fn peek(book: &Book, tab: i64, text: &str) -> Peek {
    let v = book.evaluate(tab, text);
    let text = if let crate::value::Value::Err(e) = &v { e.msg.clone() } else { v.display(book.date_format()) };
    Peek { text, kind: v.kind() }
}
