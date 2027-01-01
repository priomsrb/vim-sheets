mod common;
use common::{book, Temp};
use qcalc_engine::complete::complete;
use qcalc_engine::units;

fn texts(b: &Temp, line: &str) -> Vec<String> {
    complete(&b.book, 1, line).into_iter().map(|s| s.text).collect()
}
fn first(b: &Temp, line: &str) -> String {
    texts(b, line).first().cloned().unwrap_or_default()
}

#[test]
fn commands_and_their_arguments() {
    let mut b = book();
    b.run("tab new My trip");
    b.run("def tax(x) = x * 0.1");
    for (line, want) in [
        ("co", "color "), (":se", "set "), ("color A1 gr", "green"), ("set A1 color te", "teal"), ("clear A1 a", "all"),
        ("insert c", "col "), ("config th", "theme "), ("config theme d", "dark"), ("config hotkey o", "off"),
        ("rates ", "update"), ("tab my", "My trip"), ("tab My t", "My trip"), ("tab delete my", "My trip"),
        ("goto my", "'My trip'!"), ("undef ", "tax"), ("help vl", "VLOOKUP"), ("ai lo", "login"),
    ] {
        assert_eq!(first(&b, line), want, "{line}");
    }
    for line in ["", "   ", "/co", "find s", "ai ", "set ", "set A1 ", "'su", "=\"su"] {
        assert!(texts(&b, line).is_empty(), "{line}: {:?}", texts(&b, line));
    }
}

#[test]
fn calculations() {
    let mut b = book();
    b.run("def tax(x) = x * 0.1");
    b.set("A1", "5 km");
    for (line, want) in [
        ("=su", "SUM("), ("=1+aver", "AVERAGE("), ("ta", "tab "), ("=ta", "tax("), ("set B1 =SUM(A1, ma", "MAX("), ("=tod", "TODAY()"),
        ("5 au", "AUD"), ("5au", "AUD"), ("5 kilog", "kg"), ("5 kg to po", "lb"), ("set B1 5 kg to l", "lb"), ("=A1 to me", "m"), ("=A1 to mi", ""), ("=she", "Sheet1!"),
    ] {
        assert_eq!(first(&b, line), want, "{line}");
    }
    let energy = texts(&b, "5 kj to ");
    assert!(energy.contains(&"cal".into()) && !energy.contains(&"USD".into()), "{energy:?}");
    assert_eq!(texts(&b, "5 USD to ")[..2], ["EUR".to_string(), "GBP".to_string()].map(|s| s)[..], "other currencies");
    // The replaced part is counted as JavaScript does.
    assert_eq!(complete(&b.book, 1, "='😀'!A1 + su")[0].replace, 2);
}

#[test]
fn history_comes_last_without_repeats() {
    let mut b = book();
    for line in ["ai color the totals", "set A1 5", "ai color the totals", "ai undo that"] {
        b.book.log_console(1, "you", line, "", true).unwrap();
    }
    b.book.log_console(1, "ai", "ai color it", "", true).unwrap();
    assert_eq!(texts(&b, "ai "), ["ai undo that", "ai color the totals"]);
    assert_eq!(texts(&b, "se"), ["set ", "SEARCH(", "set A1 5"]);
}

#[test]
fn suggested_units_exist() {
    for (name, _) in units::COMMON {
        assert!(units::find(name).is_some(), "{name}");
    }
}
