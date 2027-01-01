#![allow(dead_code)]
use qcalc_engine::book::{Edit, SetCell};
use qcalc_engine::{command, parser, rates::Fetched, Book};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Temp {
    pub book: Book,
    pub dir: PathBuf,
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A new workbook with day-first dates and made-up exchange rates.
pub fn book() -> Temp {
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::set_var("QCALC_DATE_FORMAT", "d/MM/yyyy");
    let dir = std::env::temp_dir().join(format!("qcalc-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let mut book = Book::open(&dir.join("t.db")).unwrap();
    let rates = [("USD", 1.0), ("AUD", 1.5), ("EUR", 0.9), ("JPY", 150.0), ("GBP", 0.75)];
    let rates = rates.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    book.store_rates(&Fetched { rates, updated: 1_798_761_600, next: u64::MAX }).unwrap();
    Temp { book, dir }
}

impl Temp {
    pub fn set(&mut self, cell: &str, input: &str) {
        let (tab, r, _) = command::target(&self.book, 1, cell).unwrap();
        let cells = vec![SetCell { row: r.r0, col: r.c0, input: input.into() }];
        self.book.edit("test", "set", Edit::Set { tab, cells }).unwrap();
    }
    /// What the cell shows.
    pub fn get(&self, cell: &str) -> String {
        let (tab, r, _) = command::target(&self.book, 1, cell).unwrap();
        self.book.value(tab, r.r0, r.c0).display(self.book.date_format())
    }
    pub fn input(&self, cell: &str) -> String {
        let (tab, r, _) = command::target(&self.book, 1, cell).unwrap();
        self.book.tab(tab).unwrap().cells.get(&(r.r0, r.c0)).map(|c| c.input.clone()).unwrap_or_default()
    }
    pub fn run(&mut self, line: &str) -> String {
        let r = command::run(&mut self.book, 1, "test", line);
        if r.ok { r.output } else { format!("ERR {}", r.output) }
    }
    /// What a cell shows after typing this into it.
    pub fn typed(&mut self, input: &str) -> String {
        self.set("Z99", input);
        self.get("Z99")
    }
}

pub fn name(r: u32, c: u32) -> String {
    parser::cell_name(r, c)
}
