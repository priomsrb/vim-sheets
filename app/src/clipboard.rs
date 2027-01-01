//! Copying cells in a form that this app, spreadsheets and text editors all understand.

use arboard::Clipboard;
use qcalc_engine::book::{Cell, Rect};
use qcalc_engine::{value::Value, Book};
use serde::{Deserialize, Serialize};

/// Our own format, kept in an attribute of the copied HTML table. Other programs ignore it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub origin: (u32, u32),
    /// Whole rows, which are pasted by making room for them.
    pub rows: bool,
    pub cells: Vec<Vec<Cell>>,
}

pub struct Data {
    pub text: String,
    pub html: String,
}

#[derive(Serialize)]
pub struct Contents {
    pub block: Option<Block>,
    pub text: String,
    /// The table from another program; the UI reads its cells and colors.
    pub html: String,
}

const MARK: &str = "data-quick-calc=\"";

/// Other programs do not know our color names. These match the light theme in style.css.
fn hex(color: &str) -> &str {
    match color {
        "red" => "#f7c1c1",
        "orange" => "#f9cfae",
        "yellow" => "#fbe59a",
        "green" => "#cbe5ac",
        "teal" => "#a9e3d0",
        "blue" => "#bcd9f6",
        "purple" => "#d3d0f8",
        "pink" => "#f4c6d6",
        "gray" => "#d9d9d9",
        c => c,
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(s: &str) -> String {
    s.replace("&gt;", ">").replace("&lt;", "<").replace("&quot;", "\"").replace("&amp;", "&")
}

/// `plain` copies bare numbers without units, which other spreadsheets can calculate with.
pub fn build(book: &Book, tab: i64, rect: Rect, rows: bool, plain: bool) -> Data {
    let (used_rows, used_cols) = book.extent(tab);
    let colored = |f: fn(&(u32, u32)) -> u32| book.tab(tab).map_or(0, |t| t.cells.keys().map(f).max().map_or(0, |m| m + 1));
    // Do not copy thousands of empty cells past the end of the data.
    let r1 = rect.r1.min(used_rows.max(colored(|k| k.0)).max(rect.r0 + 1) - 1);
    let c1 = rect.c1.min(used_cols.max(colored(|k| k.1)).max(rect.c0 + 1) - 1);
    let (mut text, mut table, mut cells) = (vec![], String::new(), vec![]);
    for r in rect.r0..=r1 {
        let (mut line, mut block) = (vec![], vec![]);
        table.push_str("<tr>");
        for c in rect.c0..=c1 {
            let cell = book.tab(tab).and_then(|t| t.cells.get(&(r, c))).cloned().unwrap_or_default();
            let shown = match book.value(tab, r, c) {
                Value::Num(n, _) if plain => qcalc_engine::value::plain(n),
                v => v.display(book.date_format()),
            };
            let style = cell.bg.as_deref().map_or(String::new(), |b| format!(" style=\"background-color:{}\"", hex(b)));
            table.push_str(&format!("<td{style}>{}</td>", escape(&shown)));
            let quoted = shown.contains(['\t', '\n', '"']);
            line.push(if quoted { format!("\"{}\"", shown.replace('"', "\"\"")) } else { shown });
            block.push(cell);
        }
        table.push_str("</tr>");
        text.push(line.join("\t"));
        cells.push(block);
    }
    // Plain copies are for other programs, so they leave out our own format.
    let own = if plain {
        String::new()
    } else {
        let block = Block { origin: (rect.r0, rect.c0), rows, cells };
        format!(" {MARK}{}\"", escape(&serde_json::to_string(&block).unwrap_or_default()))
    };
    Data { text: text.join("\r\n"), html: format!("<table{own}>{table}</table>") }
}

/// Clipboard managers and remote desktops hold the clipboard for a moment after each change,
/// so try again for a short while before giving up.
fn patiently<T>(mut f: impl FnMut(&mut Clipboard) -> Result<T, arboard::Error>) -> Result<T, String> {
    let mut tries = 0;
    loop {
        match Clipboard::new().and_then(|mut c| f(&mut c)) {
            Ok(v) => return Ok(v),
            Err(e) if tries == 15 => return Err(format!("The clipboard is not available: {e}")),
            Err(_) => tries += 1,
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

/// Nothing of the wanted kind on the clipboard is an empty result, not an error. Only a busy
/// clipboard is worth another try; for missing HTML, Windows gives an error of no set kind.
fn optional(r: Result<String, arboard::Error>) -> Result<String, arboard::Error> {
    match r {
        Err(arboard::Error::ClipboardOccupied) => r,
        r => Ok(r.unwrap_or_default()),
    }
}

pub fn write(d: Data) -> Result<(), String> {
    patiently(|c| c.set().html(d.html.as_str(), Some(d.text.as_str())))
}

pub fn read() -> Result<Contents, String> {
    let html = patiently(|c| optional(c.get().html()))?;
    let text = patiently(|c| optional(c.get_text()))?;
    let block = own_block(&html);
    Ok(Contents { html: if block.is_some() { String::new() } else { html }, block, text })
}

fn own_block(html: &str) -> Option<Block> {
    let start = html.find(MARK)? + MARK.len();
    let end = start + html[start..].find('"')?;
    serde_json::from_str(&unescape(&html[start..end])).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use qcalc_engine::book::{Edit, SetCell};

    #[test]
    fn own_format_survives_a_round_trip() {
        let dir = std::env::temp_dir().join(format!("qcalc-clip-{}", std::process::id()));
        let mut book = Book::open(&dir.join("t.db")).unwrap();
        let set = |row, col, input: &str| SetCell { row, col, input: input.into() };
        let cells = vec![set(0, 0, "=\"a\"\"<b>&amp;\"\"\""), set(0, 1, "1234.5 kg"), set(1, 0, "'tab \"x\"")];
        book.edit("t", "t", Edit::Set { tab: 1, cells }).unwrap();
        book.edit("t", "t", Edit::Color { tab: 1, rect: Rect::cell(1, 1), color: Some("green".into()) }).unwrap();
        let whole = Rect { r0: 0, c0: 0, r1: 500, c1: 500 };
        let d = build(&book, 1, whole, true, false);
        assert_eq!(d.text, "\"a\"\"<b>&amp;\"\"\"\t1234.5 kg\r\n\"tab \"\"x\"\"\"\t");
        let b = own_block(&d.html).unwrap();
        assert_eq!((b.origin, b.rows, b.cells.len(), b.cells[0].len()), ((0, 0), true, 2, 2));
        assert_eq!(b.cells[0][0].input, "=\"a\"\"<b>&amp;\"\"\"");
        assert!(d.html.contains("background-color:#cbe5ac") && d.html.contains("&lt;b&gt;&amp;amp;"));
        let p = build(&book, 1, whole, false, true);
        assert!(p.text.contains("\t1234.5\r\n") && own_block(&p.html).is_none());
        drop(book);
        let _ = std::fs::remove_dir_all(dir);
    }
}
