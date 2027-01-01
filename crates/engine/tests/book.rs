mod common;
use common::{book, name};
use qcalc_engine::book::{Cell, Edit, Rect, SetCell};
use qcalc_engine::Book;

#[test]
fn references_recalculate_and_loops_are_caught() {
    let mut b = book();
    b.set("A1", "5");
    b.set("B1", "A1*2");
    b.set("C1", "=B1+$A$1");
    assert_eq!(b.get("C1"), "15");
    b.set("A1", "7");
    assert_eq!(b.get("C1"), "21");
    b.set("A1", "=C1");
    assert_eq!(b.get("A1"), "#CIRC!");
    b.set("A1", "1");
    assert_eq!(b.get("C1"), "3");
    b.set("D1", "=D1+1");
    assert_eq!(b.get("D1"), "#CIRC!");
}

#[test]
fn very_long_chains_do_not_overflow() {
    let mut b = book();
    let mut cells = vec![SetCell { row: 0, col: 0, input: "1".into() }];
    cells.extend((1..30_000).map(|r| SetCell { row: r, col: 0, input: format!("={}+1", name(r - 1, 0)) }));
    b.book.edit("t", "chain", Edit::Set { tab: 1, cells }).unwrap();
    assert_eq!(b.get("A30000"), "30000");
}

#[test]
fn rows_and_columns_shift_references() {
    let mut b = book();
    for r in 1..=5 {
        b.set(&format!("A{r}"), &r.to_string());
    }
    b.set("B1", "=SUM(A1:A5)");
    b.set("B2", "A3*2");
    b.run("insert row 3 2");
    assert_eq!((b.input("B1").as_str(), b.input("B2").as_str()), ("=SUM(A1:A7)", "A5*2"));
    b.run("delete row 3 2");
    assert_eq!((b.input("B1").as_str(), b.get("B1").as_str()), ("=SUM(A1:A5)", "15"));
    b.run("delete row 5");
    assert_eq!((b.input("B1").as_str(), b.get("B1").as_str()), ("=SUM(A1:A4)", "10"));
    b.run("delete row 3");
    assert_eq!(b.input("B2"), "#REF!*2");
    assert_eq!(b.get("B2"), "#REF!");
    b.run("insert col A");
    assert_eq!(b.input("C1"), "=SUM(B1:B3)");
    b.run("undo 5");
    assert_eq!((b.input("B1").as_str(), b.input("B2").as_str(), b.get("A5").as_str()), ("=SUM(A1:A5)", "A3*2", "5"));
    b.run("redo 5");
    assert_eq!(b.input("C1"), "=SUM(B1:B3)");
}

#[test]
fn tabs_reference_each_other() {
    let mut b = book();
    b.set("A1", "5");
    assert_eq!(b.run("tab new My trip"), "Added My trip");
    b.set("'My trip'!A1", "=Sheet1!A1*2");
    b.set("B1", "='My trip'!A1+1");
    assert_eq!(b.get("B1"), "11");
    b.run("tab rename Costs");
    assert_eq!(b.input("'My trip'!A1"), "=Costs!A1*2");
    assert_eq!(b.get("B1"), "11");
    b.run("tab delete My trip");
    assert_eq!(b.get("B1"), "#REF!");
    b.run("undo");
    assert_eq!(b.get("B1"), "11");
    b.run("tab delete My trip");
    assert!(b.run("tab delete").starts_with("ERR"));
    assert!(b.run("tab new costs").starts_with("ERR"));
}

#[test]
fn paste_moves_relative_references() {
    let mut b = book();
    b.set("A1", "1");
    b.set("A2", "2");
    let block = vec![vec![Cell { input: "=A1*$A$2+B$1".into(), bg: Some("green".into()) }]];
    let paste = |row, col, cover| Edit::Paste { tab: 1, row, col, cells: block.clone(), origin: Some((0, 1)), insert: false, cover };
    b.book.edit("t", "paste", paste(2, 2, None)).unwrap();
    assert_eq!(b.input("C3"), "=B3*$A$2+C$1");
    b.book.edit("t", "paste", paste(0, 1, Some((3, 1)))).unwrap();
    assert_eq!(b.input("B3"), "=A3*$A$2+B$1");
    b.book.edit("t", "paste", paste(0, 0, None)).unwrap();
    assert_eq!(b.input("A1"), "=#REF!*$A$2+A$1");
    b.run("undo 2");
    assert_eq!(b.input("B3"), "");
    b.run("set D1:D3 A1*10");
    assert_eq!(b.input("D3"), "A3*10");
}

#[test]
fn a_group_undoes_as_one_step() {
    let mut b = book();
    b.set("A1", "mine");
    b.book.group = Some("g1".into());
    b.run("set A1 1");
    b.run("color A1 red");
    b.run("set B2 2");
    b.book.group = Some("g2".into());
    b.run("set C3 3");
    b.book.group = None;
    b.run("set D4 4");
    b.run("undo 2");
    assert_eq!((b.get("C3").as_str(), b.get("B2").as_str()), ("", "2"));
    assert_eq!(b.run("undo"), "Undid: 3 changes by test");
    assert_eq!((b.get("A1").as_str(), b.get("B2").as_str()), ("mine", ""));
    assert_eq!(b.run("redo"), "Redid: 3 changes by test");
    assert_eq!((b.get("A1").as_str(), b.get("B2").as_str(), b.get("C3").as_str()), ("1", "2", ""));
}

#[test]
fn colors_and_clearing() {
    let mut b = book();
    b.set("A1", "5");
    assert_eq!(b.run("set A1:D1 color green"), "4 cells");
    b.run("clear A1:D1");
    let cells = b.book.view(1, None);
    assert!(cells.len() == 4 && cells.iter().all(|c| c.bg.as_deref() == Some("green") && c.input.is_empty()));
    b.run("color A1:D1 none");
    assert!(b.book.view(1, None).is_empty());
    b.run("color A1 #FF8800");
    assert_eq!(b.book.view(1, None)[0].bg.as_deref(), Some("#ff8800"));
    assert!(b.run("color A1 greenish").starts_with("ERR"));
    // Typing into a colored cell keeps its color.
    b.set("A1", "9");
    assert_eq!(b.book.view(1, None)[0].bg.as_deref(), Some("#ff8800"));
}

#[test]
fn saved_automatically_and_shared_between_processes() {
    let mut b = book();
    b.set("A1", "5");
    let path = b.dir.join("t.db");
    let mut other = Book::open(&path).unwrap();
    assert_eq!(other.value(1, 0, 0).display(""), "5");
    other.edit("agent", "set", Edit::Set { tab: 1, cells: vec![SetCell { row: 1, col: 0, input: "A1+1".into() }] }).unwrap();
    // A write on stale data picks up the other side's change first.
    b.set("A3", "=A1+A2");
    assert_eq!(b.get("A3"), "11");
    assert!(other.refresh().unwrap());
    assert!(!other.refresh().unwrap());
    assert_eq!(other.value(1, 2, 0).display(""), "11");
    // Either side can undo what the other did.
    b.run("undo 2");
    assert_eq!(b.get("A2"), "");
    b.book.log_console(1, "you", "1+1", "2", true).unwrap();
    assert_eq!(b.book.console(1, 10).unwrap().len(), 1);
}

#[test]
fn two_writers_at_once_lose_nothing() {
    let b = book();
    let path = b.dir.join("t.db");
    std::thread::scope(|s| {
        for col in 0..4 {
            let path = path.clone();
            s.spawn(move || {
                let mut b = Book::open(&path).unwrap();
                for row in 0..50 {
                    b.edit("t", "set", Edit::Set { tab: 1, cells: vec![SetCell { row, col, input: "1".into() }] }).unwrap();
                }
            });
        }
    });
    assert_eq!(Book::open(&path).unwrap().view(1, None).len(), 200);
}

#[test]
fn commands() {
    let mut b = book();
    assert_eq!(b.run("set A1 5 USD to AUD"), "A1 = 7.50 AUD");
    assert_eq!(b.run("set A2 = A1 * 2"), "A2 = 15.00 AUD");
    assert_eq!(b.run("set A3 = A1"), "A3 = 7.50 AUD");
    assert_eq!(b.run("set A4 = hello"), "A4 = hello");
    assert_eq!(b.run("A1 / 2"), "3.75 AUD");
    assert_eq!(b.run("A1"), "7.50 AUD");
    assert_eq!(b.run("sum(A1:A2)"), "22.50 AUD");
    assert!(b.run("get A1:B9").contains("A1  7.50 AUD  <- 5 USD to AUD"));
    assert_eq!(b.run("wibble"), "ERR Unknown command wibble. Type help to see what works");
    assert!(b.run("1/0").starts_with("ERR #DIV/0!"));
    assert_eq!(b.run("find hello"), "A4");
    b.run("set B1 10");
    assert_eq!(b.run("fill B1:B3"), "Filled B1:B3");
    assert_eq!(b.get("B3"), "10");
    assert!(b.run("set").starts_with("ERR"));
    assert!(b.run("set A1:B2").starts_with("ERR"));
    assert!(b.run("config theme pink").starts_with("ERR"));
    assert_eq!(b.run("config theme dark"), "theme dark");
    assert!(b.run("help sumif").starts_with("SUMIF(range"));
    assert!(b.run("color A1:ZZ99999 red").starts_with("ERR"));
    assert_eq!(b.get("A1"), "7.50 AUD");
    let j = b.book.cells_json(1, Rect::cell(0, 0));
    assert_eq!((j["cells"][0]["value"].as_f64(), j["cells"][0]["unit"].as_str()), (Some(7.5), Some("AUD")));
}

#[test]
fn hostile_input_does_not_crash() {
    let mut b = book();
    let deep = format!("={}1{}", "(".repeat(5000), ")".repeat(5000));
    let minus = format!("={}1", "-".repeat(40_000));
    let pow = format!("=2{}", "^2".repeat(5000));
    let sums = format!("=1{}", "+1".repeat(20_000));
    for s in [deep.as_str(), &minus, &pow, &sums, "=\"", "='", "=$", "=A1:", "=!", "=é", "=😀", "😀 5", "5 😀", "=1e999", "=A99999999", "=SUM(A1:ZZZ1000000)", "9999-99-99", "=\"é\"&\"😀\"", "=LEFT(\"😀a\",1)", "2027-01-05T", "2027-01-05 é", "=REPT(\"a\",1e18)", "=DATE(1e18,1,1)", "=EDATE(2027-01-01,1e18)", "=INDEX(A1:A2,1e18)", "=MID(\"a\",1,1e300)", "1 m^9 * 1 m^9", "=FLOOR(5,0)", "=(1 m)^9^9"] {
        b.typed(s);
    }
    b.set("A1000000", "1");
    b.set("ZZZ1", "1");
    assert_eq!(b.typed("=SUM(A1:ZZZ1000000)"), "#NUM!");
    assert!(b.run("insert row 1").starts_with("ERR"));
    for line in ["set é 5", "set 'x 5", "goto é", "def (", "insert row 0", "delete row 99999999999", "tab rename", "undo x", "width", "color"] {
        assert!(b.run(line).starts_with("ERR"), "{line}");
    }
}

#[test]
fn deep_references_stay_quick_and_correct() {
    let mut b = book();
    // Each cell uses the one above twice, so working any of them out twice would never end.
    let mut cells = vec![SetCell { row: 0, col: 0, input: "1".into() }];
    cells.extend((1..5_000).map(|r| SetCell { row: r, col: 0, input: format!("=MAX({0},{0}+1)-IF({0}>0,0,1)", name(r - 1, 0)) }));
    // A loop that is longer than one pass reaches.
    cells.extend((0..1_000).map(|r| SetCell { row: r, col: 1, input: format!("={}+1", name((r + 1) % 1_000, 1)) }));
    b.book.edit("t", "chain", Edit::Set { tab: 1, cells }).unwrap();
    assert_eq!(b.get("A5000"), "5000");
    assert_eq!(b.typed("=A5000*2"), "10000");
    assert_eq!((b.get("B1"), b.get("B700")), ("#CIRC!".into(), "#CIRC!".into()));
}

#[test]
fn a_browser_keeps_everything_as_entries() {
    use std::collections::BTreeMap;
    let mut saved: BTreeMap<String, String> = BTreeMap::new();
    let mut save = |b: &mut Book| {
        for (k, v) in b.take_changes() {
            match v {
                Some(v) => saved.insert(k, v),
                None => saved.remove(&k),
            };
        }
        saved.clone().into_iter().collect::<Vec<_>>()
    };
    let run = |b: &mut Book, l: &str| {
        let r = qcalc_engine::command::run(b, b.active_tab(), "t", l);
        assert!(r.ok, "{l}: {}", r.output);
        r.output
    };
    let mut a = Book::from_entries(vec![], "d/MM/yyyy").unwrap();
    for l in ["set A1 5 kg", "set A2 A1*2", "color A2 red", "width B 90", "def half(x) = x/2", "set A3 half(8)", "tab new Two", "set Two!A1 =Sheet1!A2", "undo", "config theme dark"] {
        run(&mut a, l);
    }
    a.log_console(1, "you", "1+1", "2", true).unwrap();
    let mut b = Book::from_entries(save(&mut a), "d/MM/yyyy").unwrap();
    assert!(a.take_changes().is_empty());
    assert_eq!(b.export(), a.export());
    assert_eq!((b.setting("theme"), b.console(1, 5).unwrap().len()), (Some("dark"), 1));
    // Undo and redo carry on where they were.
    run(&mut b, "redo");
    assert_eq!(run(&mut b, "get Two!A1"), "A1  10 kg  <- =Sheet1!A2");
    run(&mut b, "undo 100");
    assert_eq!(b.tabs.len(), 1);
    assert_eq!(b.view(1, None).len(), 0);
    run(&mut b, "redo 100");
    assert_eq!(run(&mut b, "get Two!A1"), "A1  10 kg  <- =Sheet1!A2");
    // A new edit ends redo, and a failed edit leaves nothing behind.
    run(&mut b, "undo 2");
    run(&mut b, "set A9 1");
    assert!(!qcalc_engine::command::run(&mut b, 1, "t", "redo").ok);
    let before = save(&mut b);
    assert!(b.edit_all("t", "x", vec![Edit::Set { tab: 1, cells: vec![SetCell { row: 0, col: 0, input: "no".into() }] }, Edit::DeleteTab { tab: 99 }]).is_err());
    assert_eq!(save(&mut b), before);
    b.clear_console(1).unwrap();
    assert!(b.console(1, 5).unwrap().is_empty());
}

/// The inputs in a tab's console.
fn lines(b: &Book, tab: i64) -> Vec<String> {
    b.console(tab, 1000).unwrap().into_iter().map(|l| l.input).collect()
}

#[test]
fn each_tab_has_its_own_console() {
    let t = book();
    let file = Book::open(&t.dir.join("t.db")).unwrap();
    for mut b in [file, Book::from_entries(vec![], "d/MM/yyyy").unwrap()] {
        let run = |b: &mut Book, tab: i64, l: &str| assert!(qcalc_engine::command::run(b, tab, "t", l).ok, "{l}");
        run(&mut b, 1, "tab new Two");
        b.log_console(1, "you", "one", "", true).unwrap();
        b.log_console(2, "you", "two", "", true).unwrap();
        assert_eq!((lines(&b, 1), lines(&b, 2)), (vec!["one".into()], vec!["two".into()]));
        // A busy tab does not push out the lines of another.
        for i in 0..510 {
            b.log_console(1, "you", &i.to_string(), "", true).unwrap();
        }
        assert_eq!((lines(&b, 1).len(), lines(&b, 1)[0].as_str(), lines(&b, 2)), (500, "10", vec!["two".into()]));
        run(&mut b, 1, "cls");
        assert_eq!((lines(&b, 1).len(), lines(&b, 2)), (0, vec!["two".into()]));
        // A new tab starts empty, and undo brings a deleted one back with its console.
        run(&mut b, 2, "tab delete");
        b.log_console(2, "you", "tab delete", "", true).unwrap();
        assert_eq!(lines(&b, 1), ["tab delete"]);
        run(&mut b, 1, "tab new Three");
        let three = b.tab_named("Three").unwrap().id;
        assert!(lines(&b, three).is_empty());
        run(&mut b, 1, "undo 2");
        assert_eq!(lines(&b, b.tab_named("Two").unwrap().id), ["two"]);
        // Numbers are not used again after clearing.
        let last = b.console(1, 1).unwrap()[0].id;
        run(&mut b, 1, "cls");
        run(&mut b, 2, "cls");
        b.log_console(2, "you", "x", "", true).unwrap();
        assert!(b.console(2, 1).unwrap()[0].id > last);
    }
}

#[test]
fn an_older_console_goes_to_the_tab_shown_last() {
    let mut t = book();
    t.run("tab new Two");
    t.book.set_setting("active_tab", Some("2")).unwrap();
    let path = t.dir.join("t.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch("ALTER TABLE console DROP COLUMN tab; INSERT INTO console (source, input, output, ok) VALUES ('you', 'old', '', 1);").unwrap();
    for _ in 0..2 {
        let b = Book::open(&path).unwrap();
        assert_eq!((lines(&b, 1).len(), lines(&b, 2)), (0, vec!["old".into()]));
    }
    let entries = [("t/1", r#"{"name":"A","pos":1.0}"#), ("t/2", r#"{"name":"B","pos":2.0}"#), ("s/active_tab", "2"), ("l/000000000001", r#"{"id":1,"source":"you","input":"old","output":"","ok":true}"#)];
    let mut b = Book::from_entries(entries.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), "d/MM/yyyy").unwrap();
    assert_eq!((lines(&b, 1).len(), lines(&b, 2)), (0, vec!["old".into()]));
    assert_eq!(b.take_changes().len(), 1);
}

#[test]
fn files_replace_everything_and_can_be_undone() {
    let mut a = book();
    for l in ["set A1 5 kg", "color A1 red", "width B 90", "def half(x) = x/2", "set B1 half(Trip!A1)"] {
        a.run(l);
    }
    a.run("tab new Trip");
    let trip = a.book.tab_named("Trip").unwrap().id;
    a.book.edit("t", "t", Edit::Set { tab: trip, cells: vec![SetCell { row: 0, col: 0, input: "8".into() }] }).unwrap();
    let file = a.book.export();
    let mut b = book();
    b.set("C3", "mine");
    let old = b.book.export();
    b.book.import("you", &file).unwrap();
    assert_eq!(b.book.export(), file);
    let first = b.book.tabs[0].id;
    assert_eq!(b.book.value(first, 0, 1).display(""), "4");
    b.run("undo");
    assert_eq!(b.book.export(), old);
    b.run("redo");
    assert_eq!(b.book.export(), file);
    for bad in ["", "{}", "[1]", r#"{"app":"x","version":1,"tabs":[{"name":"a"}]}"#, r#"{"app":"quick-calc","version":1,"tabs":[{"name":"a","cells":{"A0":{"input":"1"}}}]}"#, r#"{"app":"quick-calc","version":1,"tabs":[{"name":"a","cells":{"A1":{"bg":"red;x"}}}]}"#, r#"{"app":"quick-calc","version":9,"tabs":[{"name":"a"}]}"#] {
        assert!(b.book.import("you", bad).is_err(), "{bad}");
    }
    assert_eq!(b.book.export(), file);
}
