//! Keeps a workbook in an SQLite file, which several processes may have open at once.

use crate::book::{Cell, Change, ConsoleLine, Func, Result, Tab, TabMeta};
use crate::store::{Past, Saved, Store, CONSOLE_LIMIT, HISTORY_LIMIT};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub struct Sqlite {
    conn: Connection,
    /// The data version at the last load, which other processes' writes change.
    seen: i64,
}

fn sql<T>(r: rusqlite::Result<T>) -> Result<T> {
    r.map_err(|e| format!("Could not save or load: {e}"))
}

impl Sqlite {
    pub fn open(path: &Path) -> Result<Sqlite> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        let conn = sql(Connection::open(path))?;
        sql(conn.busy_timeout(std::time::Duration::from_secs(5)))?;
        sql(conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS tabs (id INTEGER PRIMARY KEY, name TEXT NOT NULL, pos REAL NOT NULL);
             CREATE TABLE IF NOT EXISTS cells (tab INTEGER, row INTEGER, col INTEGER, input TEXT NOT NULL, bg TEXT,
                 PRIMARY KEY (tab, row, col)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS widths (tab INTEGER, col INTEGER, width REAL, PRIMARY KEY (tab, col)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS funcs (key TEXT PRIMARY KEY, name TEXT, params TEXT, body TEXT);
             CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS history (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER DEFAULT (unixepoch()),
                 source TEXT, label TEXT, changes TEXT, undone INTEGER DEFAULT 0, grp TEXT);
             CREATE TABLE IF NOT EXISTS console (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER DEFAULT (unixepoch()),
                 source TEXT, input TEXT, output TEXT, ok INTEGER, tab INTEGER);
             INSERT INTO tabs SELECT 1, 'Sheet1', 1.0 WHERE NOT EXISTS (SELECT 1 FROM tabs);",
        ))?;
        // Files from before groups existed. Another process may add the column at the same moment.
        if conn.prepare("SELECT grp FROM history").is_err() {
            let added = conn.execute_batch("ALTER TABLE history ADD COLUMN grp TEXT");
            if conn.prepare("SELECT grp FROM history").is_err() {
                sql(added)?;
            }
        }
        // Files from before each tab had its own console: the lines go to the tab shown last.
        if conn.prepare("SELECT tab FROM console").is_err() {
            let added = conn.execute_batch(
                "BEGIN IMMEDIATE;
                 ALTER TABLE console ADD COLUMN tab INTEGER;
                 UPDATE console SET tab = coalesce(
                     (SELECT id FROM tabs WHERE id = (SELECT CAST(value AS INTEGER) FROM settings WHERE key = 'active_tab')),
                     (SELECT id FROM tabs ORDER BY pos LIMIT 1));
                 COMMIT;",
            );
            if added.is_err() {
                let _ = conn.execute_batch("ROLLBACK");
            }
            if conn.prepare("SELECT tab FROM console").is_err() {
                sql(added)?;
            }
        }
        Ok(Sqlite { conn, seen: 0 })
    }

    fn version(&self) -> Result<i64> {
        sql(self.conn.query_row("PRAGMA data_version", [], |r| r.get(0)))
    }
}

impl Store for Sqlite {
    fn changed(&mut self) -> Result<bool> {
        Ok(self.version()? != self.seen)
    }

    fn load(&mut self) -> Result<Saved> {
        self.seen = self.version()?;
        let c = &self.conn;
        let mut tabs: Vec<Tab> = sql(c.prepare("SELECT id, name, pos FROM tabs").and_then(|mut s| {
            s.query_map([], |r| {
                let meta = TabMeta { name: r.get(1)?, pos: r.get(2)? };
                Ok(Tab { id: r.get(0)?, meta, cells: BTreeMap::new(), widths: BTreeMap::new() })
            })?
            .collect()
        }))?;
        let index: HashMap<i64, usize> = tabs.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        sql((|| {
            let mut s = c.prepare("SELECT tab, row, col, input, bg FROM cells ORDER BY tab, row, col")?;
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                if let Some(i) = index.get(&r.get(0)?) {
                    tabs[*i].cells.insert((r.get(1)?, r.get(2)?), Cell { input: r.get(3)?, bg: r.get(4)? });
                }
            }
            let mut s = c.prepare("SELECT tab, col, width FROM widths")?;
            let mut rows = s.query([])?;
            while let Some(r) = rows.next()? {
                if let Some(i) = index.get(&r.get(0)?) {
                    tabs[*i].widths.insert(r.get(1)?, r.get(2)?);
                }
            }
            Ok(())
        })())?;
        let funcs = sql(c.prepare("SELECT key, name, params, body FROM funcs").and_then(|mut s| {
            s.query_map([], |r| Ok((r.get(0)?, Func { name: r.get(1)?, params: r.get(2)?, body: r.get(3)? })))?.collect()
        }))?;
        let settings = sql(c
            .prepare("SELECT key, value FROM settings")
            .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()))?;
        Ok(Saved { tabs, funcs, settings })
    }

    fn begin(&mut self) -> Result<()> {
        sql(self.conn.execute_batch("BEGIN IMMEDIATE"))
    }
    fn commit(&mut self) -> Result<()> {
        sql(self.conn.execute_batch("COMMIT"))
    }
    fn rollback(&mut self) {
        let _ = self.conn.execute_batch("ROLLBACK");
    }

    fn persist(&mut self, log: &[Change], forward: bool) -> Result<()> {
        sql((|| {
            let c = &self.conn;
            let mut put = c.prepare_cached("INSERT OR REPLACE INTO cells (tab, row, col, input, bg) VALUES (?, ?, ?, ?, ?)")?;
            let mut del = c.prepare_cached("DELETE FROM cells WHERE tab = ? AND row = ? AND col = ?")?;
            for change in log {
                match change {
                    Change::Cell { tab, row, col, before, after } => match if forward { after } else { before } {
                        Some(x) => put.execute(params![tab, row, col, x.input, x.bg])?,
                        None => del.execute(params![tab, row, col])?,
                    },
                    Change::Tab { id, before, after } => match if forward { after } else { before } {
                        Some(m) => c.execute("INSERT OR REPLACE INTO tabs (id, name, pos) VALUES (?, ?, ?)", params![id, m.name, m.pos])?,
                        None => c.execute("DELETE FROM tabs WHERE id = ?", [id])?,
                    },
                    Change::Width { tab, col, before, after } => match if forward { after } else { before } {
                        Some(w) => c.execute("INSERT OR REPLACE INTO widths (tab, col, width) VALUES (?, ?, ?)", params![tab, col, w])?,
                        None => c.execute("DELETE FROM widths WHERE tab = ? AND col = ?", params![tab, col])?,
                    },
                    Change::Func { key, before, after } => match if forward { after } else { before } {
                        Some(f) => c.execute("INSERT OR REPLACE INTO funcs (key, name, params, body) VALUES (?, ?, ?, ?)", params![key, f.name, f.params, f.body])?,
                        None => c.execute("DELETE FROM funcs WHERE key = ?", [key])?,
                    },
                };
            }
            Ok(())
        })())
    }

    fn set_setting(&mut self, key: &str, value: Option<&str>) -> Result<()> {
        sql(match value {
            Some(v) => self.conn.execute("INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)", [key, v]),
            None => self.conn.execute("DELETE FROM settings WHERE key = ?", [key]),
        })
        .map(|_| ())
    }

    fn add_history(&mut self, source: &str, label: &str, changes: &str, group: Option<&str>) -> Result<()> {
        sql((|| {
            self.conn.execute("DELETE FROM history WHERE undone = 1", [])?;
            self.conn.execute("INSERT INTO history (source, label, changes, grp) VALUES (?, ?, ?, ?)", params![source, label, changes, group])?;
            self.conn.execute("DELETE FROM history WHERE id <= (SELECT max(id) FROM history) - ?", [HISTORY_LIMIT])?;
            Ok(())
        })())
    }

    fn next_history(&mut self, forward: bool) -> Result<Option<Past>> {
        let order = if forward { "undone = 1 ORDER BY id" } else { "undone = 0 ORDER BY id DESC" };
        sql(self
            .conn
            .query_row(&format!("SELECT id, source, label, changes, grp FROM history WHERE {order} LIMIT 1"), [], |r| {
                Ok(Past { id: r.get(0)?, source: r.get(1)?, label: r.get(2)?, changes: r.get(3)?, group: r.get(4)? })
            })
            .optional())
    }

    fn mark_undone(&mut self, id: i64, undone: bool) -> Result<()> {
        sql(self.conn.execute("UPDATE history SET undone = ? WHERE id = ?", params![undone, id])).map(|_| ())
    }

    fn log_console(&mut self, tab: i64, source: &str, input: &str, output: &str, ok: bool) -> Result<()> {
        sql((|| {
            self.conn.execute("INSERT INTO console (tab, source, input, output, ok) VALUES (?, ?, ?, ?, ?)", params![tab, source, input, output, ok])?;
            self.conn.execute(
                "DELETE FROM console WHERE tab = ?1 AND id <= (SELECT id FROM console WHERE tab = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
                [tab, CONSOLE_LIMIT],
            )?;
            Ok(())
        })())
    }

    fn clear_console(&mut self, tab: i64) -> Result<()> {
        sql(self.conn.execute("DELETE FROM console WHERE tab = ?", [tab])).map(|_| ())
    }

    fn console(&self, tab: i64, last: u32) -> Result<Vec<ConsoleLine>> {
        let mut lines: Vec<ConsoleLine> = sql(self
            .conn
            .prepare_cached("SELECT id, source, input, output, ok FROM console WHERE tab = ? ORDER BY id DESC LIMIT ?")
            .and_then(|mut s| {
                s.query_map([tab, i64::from(last)], |r| {
                    Ok(ConsoleLine { id: r.get(0)?, tab, source: r.get(1)?, input: r.get(2)?, output: r.get(3)?, ok: r.get(4)? })
                })?
                .collect()
            }))?;
        lines.reverse();
        Ok(lines)
    }

    fn last_console_tab(&self) -> Result<i64> {
        sql(self.conn.query_row("SELECT coalesce(max(tab), 0) FROM console", [], |r| r.get(0)))
    }
}
