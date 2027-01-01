//! Built-in spreadsheet functions.

use crate::date;
use crate::eval::{finite, number, quantity, single, truthy, Eval};
use crate::js;
use crate::parser::{Expr, Op, MAX_ROW};
use crate::units::{self, Unit};
use crate::value::{err, tidy, CalcError, Res, Value};
use std::cmp::Ordering;

/// Every function with its arguments, also used for help.
pub const LIST: &[(&str, &str)] = &[
    ("SUM", "values..."), ("AVERAGE", "values..."), ("AVG", "values..."), ("MIN", "values..."),
    ("MAX", "values..."), ("COUNT", "values..."), ("COUNTA", "values..."), ("COUNTBLANK", "range"),
    ("PRODUCT", "values..."), ("MEDIAN", "values..."), ("MODE", "values..."), ("STDEV", "values..."),
    ("STDEVP", "values..."), ("VAR", "values..."), ("VARP", "values..."), ("LARGE", "range, n"),
    ("SMALL", "range, n"), ("SUMIF", "range, test, [sum_range]"), ("COUNTIF", "range, test"),
    ("AVERAGEIF", "range, test, [average_range]"), ("SUMPRODUCT", "ranges..."),
    ("IF", "test, then, [else]"), ("IFS", "test, value, ..."), ("IFERROR", "value, fallback"),
    ("SWITCH", "value, case, result, ..., [default]"), ("AND", "tests..."), ("OR", "tests..."),
    ("NOT", "test"), ("ROUND", "number, [digits]"), ("ROUNDUP", "number, [digits]"),
    ("ROUNDDOWN", "number, [digits]"), ("FLOOR", "number, [step]"), ("CEILING", "number, [step]"),
    ("INT", "number"), ("TRUNC", "number"), ("ABS", "number"), ("SIGN", "number"), ("SQRT", "number"),
    ("POWER", "base, exponent"), ("POW", "base, exponent"), ("MOD", "number, divisor"),
    ("EXP", "number"), ("LN", "number"), ("LOG", "number, [base]"), ("LOG10", "number"),
    ("LOG2", "number"), ("SIN", "angle"), ("COS", "angle"), ("TAN", "angle"), ("ASIN", "number"),
    ("ACOS", "number"), ("ATAN", "number"), ("ATAN2", "x, y"), ("RADIANS", "degrees"),
    ("DEGREES", "radians"), ("PI", ""), ("E", ""), ("FACT", "number"), ("GCD", "a, b"), ("LCM", "a, b"),
    ("RAND", ""), ("RANDBETWEEN", "low, high"), ("LEN", "text"), ("LEFT", "text, [count]"),
    ("RIGHT", "text, [count]"), ("MID", "text, start, count"), ("UPPER", "text"), ("LOWER", "text"),
    ("PROPER", "text"), ("TRIM", "text"), ("CONCAT", "values..."), ("CONCATENATE", "values..."),
    ("TEXTJOIN", "separator, skip_empty, values..."), ("SUBSTITUTE", "text, old, new"),
    ("FIND", "needle, text, [start]"), ("SEARCH", "needle, text, [start]"), ("REPT", "text, count"),
    ("VALUE", "text"), ("EXACT", "a, b"), ("TODAY", ""), ("NOW", ""), ("DATE", "year, month, day"),
    ("YEAR", "date"), ("MONTH", "date"), ("DAY", "date"), ("WEEKDAY", "date, [type]"),
    ("DAYS", "end, start"), ("EDATE", "date, months"), ("EOMONTH", "date, months"),
    ("DATEDIF", "start, end, \"D\"|\"M\"|\"Y\""), ("NETWORKDAYS", "start, end"),
    ("VLOOKUP", "key, range, column, [approximate]"), ("XLOOKUP", "key, keys, results, [fallback]"),
    ("INDEX", "range, row, [column]"), ("MATCH", "key, range, [type]"),
    ("CONVERT", "number, \"from\", \"to\""), ("ISBLANK", "value"), ("ISNUMBER", "value"),
    ("ISTEXT", "value"), ("ISERROR", "value"), ("ROW", "[cell]"), ("COLUMN", "[cell]"),
    ("JS", "\"script\", arguments..."),
];

pub fn is_builtin(name: &str) -> bool {
    LIST.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
}

/// Walks the values that count as numbers. Text and true/false inside ranges are skipped.
fn numbers(vals: &[Value]) -> Result<Vec<Value>, CalcError> {
    let mut out = vec![];
    for v in vals {
        match v {
            Value::Arr(rows) => {
                for x in rows.iter().flatten() {
                    match x {
                        Value::Err(e) => return Err(e.clone()),
                        Value::Num(..) | Value::Date(_) => out.push(x.clone()),
                        _ => {}
                    }
                }
            }
            Value::Empty => {}
            Value::Num(..) | Value::Date(_) => out.push(v.clone()),
            v => out.push(Value::num(number(v)?)),
        }
    }
    Ok(out)
}

fn flat(vals: &[Value]) -> Vec<&Value> {
    vals.iter()
        .flat_map(|v| match v {
            Value::Arr(rows) => rows.iter().flatten().collect::<Vec<_>>(),
            v => vec![v],
        })
        .collect()
}

fn sum(ev: &Eval, list: &[Value]) -> Res {
    let mut total: Option<Value> = None;
    for v in list {
        // Dates have no meaningful sum; treat them as their day numbers.
        let v = if let Value::Date(d) = v { Value::num(*d) } else { v.clone() };
        total = Some(match total {
            None => v,
            Some(t) => ev.add(t, v, 1.0)?,
        });
    }
    Ok(total.unwrap_or(Value::num(0.0)))
}

/// Amounts all expressed in the first one's unit, for statistics.
fn same_unit(ev: &Eval, list: &[Value]) -> Result<(Vec<f64>, Unit), CalcError> {
    let mut unit = Unit::none();
    let mut out = vec![];
    for v in list {
        let (n, u) = quantity(v)?;
        if unit.is_none() {
            unit = u.clone();
        }
        out.push(if u.is_none() { n } else { units::convert(n, &u, &unit, ev.book.rates())? });
    }
    Ok((out, unit))
}

fn extreme(ev: &Eval, list: Vec<Value>, want: Ordering) -> Res {
    let mut it = list.into_iter();
    let Some(mut best) = it.next() else { return Ok(Value::num(0.0)) };
    for v in it {
        if ev.compare(&v, &best)? == want {
            best = v;
        }
    }
    Ok(best)
}

fn variance(ev: &Eval, list: &[Value], sample: bool) -> Result<(f64, Unit), CalcError> {
    let (v, u) = same_unit(ev, list)?;
    let n = v.len() as f64;
    let div = if sample { n - 1.0 } else { n };
    if div <= 0.0 {
        return err("#DIV/0!", "There are not enough numbers");
    }
    let mean = v.iter().sum::<f64>() / n;
    Ok((v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / div, u))
}

/// A SUMIF-style test such as ">=5", "<>done" or "app*".
fn matcher<'a>(ev: &'a Eval, test: Value) -> impl Fn(&Value) -> bool + 'a {
    let (op, target) = match &test {
        Value::Text(s) => {
            let (op, rest) = [("<=", Op::Le), (">=", Op::Ge), ("<>", Op::Ne), ("=", Op::Eq), ("<", Op::Lt), (">", Op::Gt)]
                .into_iter()
                .find_map(|(p, op)| s.strip_prefix(p).map(|r| (op, r)))
                .unwrap_or((Op::Eq, s));
            (op, ev.book.literal(rest.trim()))
        }
        v => (Op::Eq, v.clone()),
    };
    move |v| {
        if matches!(v, Value::Err(_)) {
            return false;
        }
        if let (Value::Text(p), Op::Eq | Op::Ne) = (&target, op) {
            let hit = match v {
                Value::Text(s) => wildcard(&p.to_lowercase(), &s.to_lowercase()),
                Value::Empty => p.is_empty(),
                _ => false,
            };
            return hit == (op == Op::Eq);
        }
        let comparable = matches!(
            (v, &target),
            (Value::Num(..) | Value::Date(_), Value::Num(..) | Value::Date(_))
                | (Value::Text(_), Value::Text(_))
                | (Value::Bool(_), Value::Bool(_))
        );
        if !comparable {
            return op == Op::Ne;
        }
        matches!(ev.binary(op, v.clone(), target.clone()), Ok(Value::Bool(true)))
    }
}

fn wildcard(p: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (p.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < s.len() {
        if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if let Some((si, sj)) = star {
            star = Some((si, sj + 1));
            i = si + 1;
            j = sj + 1;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

fn to_date(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Date(d) => Ok(*d),
        Value::Num(n, u) if u.is_none() && (1.0..2958466.0).contains(n) => Ok(*n),
        v => err("#VALUE!", format!("Expected a date, not {}", v.kind())),
    }
}

fn rows_of(v: Value) -> Vec<Vec<Value>> {
    match v {
        Value::Arr(r) => r,
        v => vec![vec![v]],
    }
}

#[cfg(target_arch = "wasm32")]
use crate::host::random;
#[cfg(not(target_arch = "wasm32"))]
fn random() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new().build_hasher().finish();
    (bits >> 11) as f64 / (1u64 << 53) as f64
}

pub fn call(ev: &Eval, name: &str, args: &[Expr]) -> Res {
    let upper = name.to_uppercase();
    let book = ev.book;
    if let Some((params, body)) = book.function(name) {
        let vals = args.iter().map(|a| ev.eval(a)).collect::<Result<Vec<_>, _>>()?;
        return js::call(params, body, &vals);
    }
    let Some((_, usage)) = LIST.iter().find(|(n, _)| *n == upper) else {
        return err("#NAME?", format!("There is no function called {name}"));
    };
    let bad = || err::<Value>("#ARGS!", format!("Use {upper}({usage})"));
    // The fewest and most arguments, read from the usage text.
    let required = usage.split(", ").filter(|p| !p.is_empty() && !p.starts_with('[') && *p != "...").count();
    let max = if usage.contains("...") { usize::MAX } else { usage.split(", ").filter(|p| !p.is_empty()).count() };
    let min = if matches!(upper.as_str(), "SWITCH" | "TEXTJOIN") { 3 } else if upper == "JS" { 1 } else { required };
    if args.len() < min || args.len() > max {
        return bad();
    }

    // Functions that must not evaluate every argument, or that look at the reference itself.
    match upper.as_str() {
        "IF" => {
            return if truthy(&ev.scalar(&args[0])?)? {
                ev.scalar(&args[1])
            } else {
                args.get(2).map_or(Ok(Value::Bool(false)), |e| ev.scalar(e))
            };
        }
        "IFS" => {
            for pair in args.chunks(2) {
                let [test, value] = pair else { return bad() };
                if truthy(&ev.scalar(test)?)? {
                    return ev.scalar(value);
                }
            }
            return err("#N/A", "No test in IFS was true");
        }
        "IFERROR" => return ev.scalar(&args[0]).or_else(|_| ev.scalar(&args[1])),
        "ISERROR" => return Ok(Value::Bool(ev.scalar(&args[0]).is_err())),
        "SWITCH" => {
            let v = ev.scalar(&args[0])?;
            let mut rest = args[1..].chunks_exact(2);
            for pair in rest.by_ref() {
                if ev.equal(&v, &ev.scalar(&pair[0])?)? {
                    return ev.scalar(&pair[1]);
                }
            }
            return match rest.remainder() {
                [default] => ev.scalar(default),
                _ => err("#N/A", "No case in SWITCH matched"),
            };
        }
        "ROW" | "COLUMN" => {
            let at = match args.first() {
                Some(Expr::Ref(r)) => Some((r.a.row, r.a.col)),
                Some(_) => return bad(),
                None => ev.at,
            };
            let Some((r, c)) = at else { return bad() };
            return Ok(Value::num(f64::from(if upper == "ROW" { r } else { c }) + 1.0));
        }
        "COUNTBLANK" => {
            let Expr::Ref(r) = &args[0] else { return bad() };
            let b = r.b.unwrap_or(r.a);
            let rows = if r.cols { MAX_ROW + 1 } else { b.row - r.a.row + 1 };
            let filled = flat(&[ev.eval(&args[0])?])
                .iter()
                .filter(|v| !matches!(v, Value::Empty) && !matches!(v, Value::Text(s) if s.is_empty()))
                .count();
            return Ok(Value::num(f64::from(rows) * f64::from(b.col - r.a.col + 1) - filled as f64));
        }
        _ => {}
    }

    let vals = args.iter().map(|a| ev.eval(a)).collect::<Result<Vec<_>, _>>()?;
    let one = |i: usize| -> Res { single(vals.get(i).cloned().unwrap_or(Value::Empty)) };
    let num = |i: usize| -> Result<f64, CalcError> { number(&one(i)?) };
    let num_or = |i: usize, d: f64| -> Result<f64, CalcError> {
        match vals.get(i) {
            None | Some(Value::Empty) => Ok(d),
            _ => num(i),
        }
    };
    let text = |i: usize| -> Result<String, CalcError> { Ok(one(i)?.display(book.date_format())) };
    let day = |i: usize| -> Result<f64, CalcError> { to_date(&one(i)?) };
    let n = |x: f64| -> Res { finite(x, Unit::none()) };
    let txt = |s: String| -> Res {
        if s.len() > 100_000 { err("#VALUE!", "The text is too long") } else { Ok(Value::Text(s)) }
    };
    let angle = |i: usize| -> Result<f64, CalcError> {
        let (x, u) = quantity(&one(i)?)?;
        if u.is_none() { Ok(x) } else { units::convert(x, &u, &units::find("rad").unwrap(), book.rates()) }
    };

    match upper.as_str() {
        "SUM" => sum(ev, &numbers(&vals)?),
        "AVERAGE" | "AVG" => {
            let list = numbers(&vals)?;
            if list.is_empty() {
                return err("#DIV/0!", "There are no numbers to average");
            }
            ev.binary(Op::Div, sum(ev, &list)?, Value::num(list.len() as f64))
        }
        "MIN" => extreme(ev, numbers(&vals)?, Ordering::Less),
        "MAX" => extreme(ev, numbers(&vals)?, Ordering::Greater),
        "COUNT" => n(flat(&vals).iter().filter(|v| matches!(v, Value::Num(..) | Value::Date(_))).count() as f64),
        "COUNTA" => n(flat(&vals).iter().filter(|v| !matches!(v, Value::Empty)).count() as f64),
        "PRODUCT" => {
            let mut total = Value::num(1.0);
            for v in numbers(&vals)? {
                total = ev.binary(Op::Mul, total, v)?;
            }
            Ok(total)
        }
        "MEDIAN" => {
            let (mut v, u) = same_unit(ev, &numbers(&vals)?)?;
            if v.is_empty() {
                return err("#NUM!", "There are no numbers");
            }
            v.sort_by(f64::total_cmp);
            let m = v.len() / 2;
            finite(if v.len() % 2 == 1 { v[m] } else { (v[m - 1] + v[m]) / 2.0 }, u)
        }
        "MODE" => {
            let (mut v, u) = same_unit(ev, &numbers(&vals)?)?;
            v.sort_by(f64::total_cmp);
            let mut best = (0, f64::NAN);
            for run in v.chunk_by(|a, b| a == b) {
                if run.len() > best.0 {
                    best = (run.len(), run[0]);
                }
            }
            if best.0 < 2 { err("#N/A", "No value appears more than once") } else { finite(best.1, u) }
        }
        "STDEV" | "STDEVP" => {
            let (v, u) = variance(ev, &numbers(&vals)?, upper == "STDEV")?;
            finite(v.sqrt(), u)
        }
        "VAR" | "VARP" => {
            let (v, u) = variance(ev, &numbers(&vals)?, upper == "VAR")?;
            finite(v, u.pow(2))
        }
        "LARGE" | "SMALL" => {
            let (mut v, u) = same_unit(ev, &numbers(&vals[..1])?)?;
            v.sort_by(f64::total_cmp);
            if upper == "LARGE" {
                v.reverse();
            }
            let k = num(1)?;
            if k < 1.0 || k as usize > v.len() {
                return err("#NUM!", "There are not that many numbers");
            }
            finite(v[k as usize - 1], u)
        }
        "SUMIF" | "COUNTIF" | "AVERAGEIF" => {
            let hit = matcher(ev, one(1)?);
            let keys = rows_of(vals[0].clone());
            if upper == "COUNTIF" {
                return n(keys.iter().flatten().filter(|v| hit(v)).count() as f64);
            }
            let pick = vals.get(2).cloned().map_or_else(|| keys.clone(), rows_of);
            let mut list = vec![];
            for (i, row) in keys.iter().enumerate() {
                for (j, k) in row.iter().enumerate() {
                    if hit(k) {
                        if let Some(v) = pick.get(i).and_then(|r| r.get(j)) {
                            list.push(v.clone());
                        }
                    }
                }
            }
            let list = numbers(&[Value::Arr(vec![list])])?;
            let total = sum(ev, &list)?;
            if upper == "SUMIF" {
                return Ok(total);
            }
            ev.binary(Op::Div, total, Value::num(list.len() as f64))
        }
        "SUMPRODUCT" => {
            let arrs: Vec<_> = vals.iter().cloned().map(rows_of).collect();
            let mut list = vec![];
            for (i, row) in arrs[0].iter().enumerate() {
                for j in 0..row.len() {
                    let mut p = Value::num(1.0);
                    for a in &arrs {
                        let v = a.get(i).and_then(|r| r.get(j)).cloned().unwrap_or(Value::Empty);
                        let v = if matches!(v, Value::Text(_)) { Value::Empty } else { single(v)? };
                        p = ev.binary(Op::Mul, p, v)?;
                    }
                    if !matches!(&p, Value::Num(x, _) if *x == 0.0) {
                        list.push(p);
                    }
                }
            }
            sum(ev, &list)
        }
        "AND" | "OR" => {
            let want_all = upper == "AND";
            for v in flat(&vals) {
                if matches!(v, Value::Empty) {
                    continue;
                }
                if truthy(v)? != want_all {
                    return Ok(Value::Bool(!want_all));
                }
            }
            Ok(Value::Bool(want_all))
        }
        "NOT" => Ok(Value::Bool(!truthy(&one(0)?)?)),
        "ROUND" | "ROUNDUP" | "ROUNDDOWN" => {
            let (x, u) = quantity(&one(0)?)?;
            let p = 10f64.powi(num_or(1, 0.0)?.clamp(-300.0, 300.0) as i32);
            // tidy() first, so that 1.005 rounds up despite its binary approximation.
            let s = tidy(x * p);
            let r = match upper.as_str() {
                "ROUND" => s.round(),
                "ROUNDUP" => s.signum() * s.abs().ceil(),
                _ => s.trunc(),
            };
            finite(if (x * p).is_finite() { r / p } else { x }, u)
        }
        "FLOOR" | "CEILING" => {
            let (x, u) = quantity(&one(0)?)?;
            let step = num_or(1, 1.0)?.abs();
            if step == 0.0 {
                return err("#DIV/0!", "The step cannot be zero");
            }
            let q = tidy(x / step);
            finite(tidy(if upper == "FLOOR" { q.floor() } else { q.ceil() } * step), u)
        }
        "INT" | "TRUNC" | "ABS" => {
            let (x, u) = quantity(&one(0)?)?;
            finite(match upper.as_str() { "INT" => tidy(x).floor(), "TRUNC" => tidy(x).trunc(), _ => x.abs() }, u)
        }
        "SIGN" => { let x = num(0)?; n(if x == 0.0 { 0.0 } else { x.signum() }) }
        "SQRT" => {
            let (x, u) = quantity(&one(0)?)?;
            match u.sqrt() {
                Some(u) => finite(x.sqrt(), u),
                None if u.is_percent() => n((x / 100.0).sqrt()),
                None => err("#UNIT!", "This unit has no square root"),
            }
        }
        "POWER" | "POW" => ev.binary(Op::Pow, one(0)?, one(1)?),
        "MOD" => {
            let (x, u) = quantity(&one(0)?)?;
            let (y, v) = quantity(&one(1)?)?;
            let y = if u.is_none() || v.is_none() { y } else { units::convert(y, &v, &u, book.rates())? };
            if y == 0.0 { err("#DIV/0!", "Cannot divide by zero") } else { finite(tidy(x - y * tidy(x / y).floor()), u) }
        }
        "EXP" => n(num(0)?.exp()),
        "LN" => n(num(0)?.ln()),
        "LOG10" => n(num(0)?.log10()),
        "LOG2" => n(num(0)?.log2()),
        "LOG" => { let b = num_or(1, 10.0)?; n(if b == 10.0 { num(0)?.log10() } else { tidy(num(0)?.ln() / b.ln()) }) }
        "SIN" => n(tidy_trig(angle(0)?.sin())),
        "COS" => n(tidy_trig(angle(0)?.cos())),
        "TAN" => n(tidy_trig(angle(0)?.tan())),
        "ASIN" => n(num(0)?.asin()),
        "ACOS" => n(num(0)?.acos()),
        "ATAN" => n(num(0)?.atan()),
        "ATAN2" => n(num(1)?.atan2(num(0)?)),
        "RADIANS" => n(num(0)?.to_radians()),
        "DEGREES" => n(num(0)?.to_degrees()),
        "PI" => n(std::f64::consts::PI),
        "E" => n(std::f64::consts::E),
        "FACT" => {
            let x = num(0)?.floor();
            if !(0.0..=170.0).contains(&x) { err("#NUM!", "FACT needs a number from 0 to 170") } else { n((1..=x as u64).map(|i| i as f64).product()) }
        }
        "GCD" | "LCM" => {
            let (a, b) = (num(0)?.abs().trunc(), num(1)?.abs().trunc());
            let (mut x, mut y) = (a, b);
            while y != 0.0 {
                (x, y) = (y, x % y);
            }
            n(if upper == "GCD" { x } else if x == 0.0 { 0.0 } else { a / x * b })
        }
        "RAND" => n(random()),
        "RANDBETWEEN" => {
            let (lo, hi) = (num(0)?.ceil(), num(1)?.floor());
            if lo > hi { err("#NUM!", "The low end is above the high end") } else { n(lo + (random() * (hi - lo + 1.0)).floor()) }
        }
        "LEN" => n(text(0)?.chars().count() as f64),
        "LEFT" => txt(text(0)?.chars().take(num_or(1, 1.0)?.max(0.0) as usize).collect()),
        "RIGHT" => {
            let s: Vec<char> = text(0)?.chars().collect();
            txt(s[s.len().saturating_sub(num_or(1, 1.0)?.max(0.0) as usize)..].iter().collect())
        }
        "MID" => {
            let start = num(1)?;
            if start < 1.0 {
                return err("#VALUE!", "The start position begins at 1");
            }
            txt(text(0)?.chars().skip(start as usize - 1).take(num(2)?.max(0.0) as usize).collect())
        }
        "UPPER" => txt(text(0)?.to_uppercase()),
        "LOWER" => txt(text(0)?.to_lowercase()),
        "PROPER" => {
            let mut start = true;
            txt(text(0)?.chars().flat_map(|c| {
                let out: Vec<char> = if start { c.to_uppercase().collect() } else { c.to_lowercase().collect() };
                start = !c.is_alphabetic();
                out
            }).collect())
        }
        "TRIM" => txt(text(0)?.split_whitespace().collect::<Vec<_>>().join(" ")),
        "CONCAT" | "CONCATENATE" => {
            first_error(&vals)?;
            txt(flat(&vals).iter().map(|v| v.display(book.date_format())).collect())
        }
        "TEXTJOIN" => {
            first_error(&vals)?;
            let skip = truthy(&one(1)?)?;
            let parts: Vec<String> = flat(&vals[2..]).iter().map(|v| v.display(book.date_format())).filter(|s| !skip || !s.is_empty()).collect();
            txt(parts.join(&text(0)?))
        }
        "SUBSTITUTE" => {
            let old = text(1)?;
            let s = text(0)?;
            txt(if old.is_empty() { s } else { s.replace(&old, &text(2)?) })
        }
        "FIND" | "SEARCH" => {
            let fold = |s: String| -> Vec<char> { if upper == "SEARCH" { s.to_lowercase() } else { s }.chars().collect() };
            let (needle, hay) = (fold(text(0)?), fold(text(1)?));
            let from = num_or(2, 1.0)?.max(1.0) as usize - 1;
            match (from..=hay.len().saturating_sub(needle.len())).find(|i| hay[*i..].starts_with(&needle)) {
                Some(i) => n(i as f64 + 1.0),
                None => err("#VALUE!", "The text was not found"),
            }
        }
        "REPT" => {
            let (s, k) = (text(0)?, num(1)?.max(0.0));
            if s.len() as f64 * k > 100_000.0 { err("#VALUE!", "The text is too long") } else { txt(s.repeat(k as usize)) }
        }
        "VALUE" => match book.literal(&text(0)?) {
            Value::Text(s) => err("#VALUE!", format!("\"{s}\" is not a number")),
            v => Ok(v),
        },
        "EXACT" => Ok(Value::Bool(text(0)? == text(1)?)),
        "TODAY" => Ok(Value::Date(date::today())),
        "NOW" => Ok(Value::Date(date::now())),
        "DATE" => {
            let (y, m, d) = (num(0)?, num(1)?, num(2)?);
            // Months and days past the end roll over, as in other spreadsheets.
            date::serial(y as i64, 1, 1)
                .and_then(|s| date::add_months(s, m as i64 - 1))
                .map(|s| s + d.floor() - 1.0)
                .filter(|s| (1.0..2958466.0).contains(s))
                .map_or_else(|| err("#NUM!", "The date is out of range"), |s| Ok(Value::Date(s)))
        }
        "YEAR" => n(date::civil(day(0)?).0 as f64),
        "MONTH" => n(date::civil(day(0)?).1 as f64),
        "DAY" => n(date::civil(day(0)?).2 as f64),
        "WEEKDAY" => {
            let w = date::weekday(day(0)?) as f64;
            n(match num_or(1, 1.0)? as i64 { 2 => (w + 6.0) % 7.0 + 1.0, 3 => (w + 6.0) % 7.0, _ => w + 1.0 })
        }
        "DAYS" => n(day(0)?.floor() - day(1)?.floor()),
        "EDATE" | "EOMONTH" => {
            let d = date::add_months(day(0)?.floor(), num(1)? as i64);
            let d = d.map(|d| if upper == "EOMONTH" {
                let (y, m, dd) = date::civil(d);
                d + (date::days_in_month(y, m) - dd) as f64
            } else { d });
            d.map_or_else(|| err("#NUM!", "The date is out of range"), |d| Ok(Value::Date(d)))
        }
        "DATEDIF" => {
            let (a, b) = (day(0)?.floor(), day(1)?.floor());
            if a > b {
                return err("#NUM!", "The start date is after the end date");
            }
            let ((y1, m1, d1), (y2, m2, d2)) = (date::civil(a), date::civil(b));
            let months = (y2 - y1) * 12 + m2 - m1 - i64::from(d2 < d1);
            match text(2)?.to_uppercase().as_str() {
                "D" => n(b - a),
                "M" => n(months as f64),
                "Y" => n((months / 12) as f64),
                "YM" => n((months % 12) as f64),
                _ => bad(),
            }
        }
        "NETWORKDAYS" => {
            let (a, b) = (day(0)?.floor(), day(1)?.floor());
            let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
            let weeks = ((hi - lo + 1.0) / 7.0).floor();
            let extra = (0..(hi - lo + 1.0) as i64 % 7).filter(|i| !matches!(date::weekday(lo + *i as f64), 0 | 6)).count();
            n(sign * (weeks * 5.0 + extra as f64))
        }
        "VLOOKUP" => {
            let key = one(0)?;
            let rows = rows_of(vals[1].clone());
            let col = num(2)? as usize;
            if col < 1 || rows.first().is_none_or(|r| col > r.len()) {
                return err("#REF!", "The column number is outside the range");
            }
            // Unlike the old default, match exactly unless asked not to.
            let approx = vals.len() > 3 && truthy(&one(3)?)?;
            let keys: Vec<&Value> = rows.iter().map(|r| &r[0]).collect();
            match position(ev, &key, &keys, i32::from(approx))? {
                Some(i) => single(rows[i][col - 1].clone()),
                None => err("#N/A", "The value was not found"),
            }
        }
        "XLOOKUP" => {
            let key = one(0)?;
            let results = flat(&vals[2..3]);
            match position(ev, &key, &flat(&vals[1..2]), 0)? {
                Some(i) => single(results.get(i).map_or(Value::Empty, |v| (*v).clone())),
                None if vals.len() > 3 => one(3),
                None => err("#N/A", "The value was not found"),
            }
        }
        "MATCH" => match position(ev, &one(0)?, &flat(&vals[1..2]), num_or(2, 0.0)? as i32)? {
            Some(i) => n(i as f64 + 1.0),
            None => err("#N/A", "The value was not found"),
        },
        "INDEX" => {
            let rows = rows_of(vals[0].clone());
            let (mut r, mut c) = (num(1)? as usize, num_or(2, 1.0)? as usize);
            if rows.len() == 1 && vals.len() == 2 {
                (r, c) = (1, r);
            }
            // The range was trimmed to the used cells, so anything past it is empty.
            if r < 1 || c < 1 {
                return err("#REF!", "Rows and columns begin at 1");
            }
            single(rows.get(r - 1).and_then(|x| x.get(c - 1)).cloned().unwrap_or(Value::Empty))
        }
        "CONVERT" => {
            let unit = |i| -> Result<Unit, CalcError> {
                let s = text(i)?;
                units::find(&s).map_or_else(|| err("#UNIT!", format!("Unknown unit {s}")), Ok)
            };
            let to = unit(2)?;
            finite(units::convert(num(0)?, &unit(1)?, &to, book.rates())?, to)
        }
        "ISBLANK" => Ok(Value::Bool(matches!(one(0)?, Value::Empty))),
        "ISNUMBER" => Ok(Value::Bool(matches!(one(0)?, Value::Num(..) | Value::Date(_)))),
        "ISTEXT" => Ok(Value::Bool(matches!(one(0)?, Value::Text(_)))),
        "JS" => {
            // Arguments are available as a, b, c... and together as args.
            let names: Vec<String> = (0..vals.len() - 1).map(|i| if i < 26 { ((b'a' + i as u8) as char).to_string() } else { format!("a{i}") }).collect();
            let list = names.join(",");
            let body = text(0)?;
            let body = if body.trim_start().starts_with('{') {
                format!("{{ const args = [{list}]; {} }}", body.trim().trim_start_matches('{').trim_end_matches('}'))
            } else {
                format!("((args) => ({body}\n))([{list}])")
            };
            js::call(&list, &body, &vals[1..])
        }
        _ => bad(),
    }
}

fn tidy_trig(x: f64) -> f64 {
    // sin(pi) should be 0, not 1.2e-16.
    if x.abs() < 1e-15 { 0.0 } else { x }
}

fn first_error(vals: &[Value]) -> Result<(), CalcError> {
    match flat(vals).into_iter().find_map(|v| if let Value::Err(e) = v { Some(e.clone()) } else { None }) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Finds a key. `mode` 0 is exact; 1 takes the last value not above it; -1 the last not below it.
fn position(ev: &Eval, key: &Value, list: &[&Value], mode: i32) -> Result<Option<usize>, CalcError> {
    if mode == 0 {
        for (i, v) in list.iter().enumerate() {
            let hit = match (key, v) {
                (_, Value::Err(_)) => false,
                (Value::Text(p), Value::Text(s)) => wildcard(&p.to_lowercase(), &s.to_lowercase()),
                (_, Value::Empty) => false,
                _ => ev.equal(key, v).unwrap_or(false),
            };
            if hit {
                return Ok(Some(i));
            }
        }
        return Ok(None);
    }
    let mut best = None;
    for (i, v) in list.iter().enumerate() {
        if matches!(v, Value::Empty | Value::Err(_)) {
            continue;
        }
        let o = ev.compare(v, key)?;
        if o.is_eq() || (mode > 0) == o.is_lt() {
            best = Some(i);
        } else {
            break;
        }
    }
    Ok(best)
}
