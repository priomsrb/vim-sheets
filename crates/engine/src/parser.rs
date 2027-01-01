//! Turns what the user typed into an expression tree.
//!
//! Input without a leading `=` is parsed in *implicit* mode: if it does not read as a
//! calculation the parse fails and the cell is plain text, so "Hotel" or "4 nights" stay text.

use crate::date;
use crate::units::{self, Unit};
use std::fmt;
use std::ops::Range;

pub const MAX_ROW: u32 = 999_999;
pub const MAX_COL: u32 = 18_277; // ZZZ

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRef {
    pub row: u32,
    pub col: u32,
    pub abs_row: bool,
    pub abs_col: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RefNode {
    pub sheet: Option<String>,
    pub a: CellRef,
    /// The far corner when this is a range.
    pub b: Option<CellRef>,
    /// A whole-column range such as `A:C`.
    pub cols: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add, Sub, Mul, Div, Pow, Concat, Eq, Ne, Lt, Gt, Le, Ge,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Date(f64),
    Ref(RefNode),
    RefError,
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    /// Attaches a unit to a number: `5 kg`.
    Quantity(Box<Expr>, Unit),
    /// `x to unit`
    Convert(Box<Expr>, Unit),
    Name(String),
    Missing,
}

#[derive(Debug)]
pub struct Parsed {
    pub expr: Expr,
    /// Where each cell reference sits in the input, so that it can be rewritten.
    pub refs: Vec<(Range<usize>, RefNode)>,
    /// Region-dependent dates like 3/4/2027, with the day they were understood as.
    pub local_dates: Vec<(Range<usize>, f64)>,
}

/// A long sum is a deep tree, and freeing it the usual way could run out of stack.
impl Drop for Parsed {
    fn drop(&mut self) {
        let mut rest = vec![std::mem::replace(&mut self.expr, Expr::Missing)];
        while let Some(e) = rest.pop() {
            match e {
                Expr::Bin(_, a, b) => rest.extend([*a, *b]),
                Expr::Neg(a) | Expr::Quantity(a, _) | Expr::Convert(a, _) => rest.push(*a),
                Expr::Call(_, args) => rest.extend(args),
                _ => {}
            }
        }
    }
}

pub struct Options<'a> {
    /// No leading `=`: anything doubtful is an error, so that the cell becomes text.
    pub implicit: bool,
    pub date_pattern: &'a str,
    pub is_function: &'a dyn Fn(&str) -> bool,
}

pub fn col_name(mut c: u32) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (c % 26) as u8) as char);
        if c < 26 {
            return s;
        }
        c = c / 26 - 1;
    }
}

pub fn col_number(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    let mut n = 0u32;
    for c in s.chars() {
        if !c.is_ascii_alphabetic() {
            return None;
        }
        n = n * 26 + (c.to_ascii_uppercase() as u32 - 'A' as u32 + 1);
    }
    Some(n - 1)
}

pub fn cell_name(row: u32, col: u32) -> String {
    format!("{}{}", col_name(col), row + 1)
}

pub fn sheet_prefix(name: &str) -> String {
    let simple = name.chars().next().is_some_and(|c| c.is_alphabetic())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !["to", "in", "as", "of"].contains(&name.to_lowercase().as_str());
    if simple { format!("{name}!") } else { format!("'{}'!", name.replace('\'', "''")) }
}

impl fmt::Display for CellRef {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let d = |b| if b { "$" } else { "" };
        write!(f, "{}{}{}{}", d(self.abs_col), col_name(self.col), d(self.abs_row), self.row + 1)
    }
}

impl fmt::Display for RefNode {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if let Some(s) = &self.sheet {
            f.write_str(&sheet_prefix(s))?;
        }
        let d = |b| if b { "$" } else { "" };
        match &self.b {
            Some(b) if self.cols => write!(
                f, "{}{}:{}{}", d(self.a.abs_col), col_name(self.a.col), d(b.abs_col), col_name(b.col)
            ),
            Some(b) => write!(f, "{}:{}", self.a, b),
            None => write!(f, "{}", self.a),
        }
    }
}

// ---------------------------------------------------------------- lexer

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    /// `raw` is kept because after a number `m2` is a unit, not cell M2.
    Ref(CellRef, String),
    Quoted(String),
    Date(f64),
    Op(&'static str),
    RefErr,
    End,
}

type PResult<T> = Result<T, String>;

const OPS: [&str; 27] = [
    "<=", ">=", "<>", "!=", "==", "->", "**", "+", "-", "*", "/", "^", "&", "(", ")", ",", ";",
    ":", "!", "=", "<", ">", "%", "×", "÷", "−", "·",
];

fn lex(src: &str, start: usize, opt: &Options) -> PResult<Vec<(Tok, Range<usize>)>> {
    let b = src.as_bytes();
    let mut i = start;
    let mut depth = 0;
    let mut out = vec![];
    let digits = |from: usize| b[from.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
    while i < b.len() {
        let rest = &src[i..];
        let c = rest.chars().next().unwrap();
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let at = i;
        if let Some((d, len)) = lex_date(rest, opt)? {
            i += len;
            out.push((Tok::Date(d), at..i));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && digits(i + 1) > 0) {
            let mut text = String::new();
            let n = digits(i);
            text.push_str(&src[i..i + n]);
            i += n;
            // "1,230.50" typed on its own; inside parentheses a comma separates arguments.
            if opt.implicit && depth == 0 && (1..=3).contains(&n) {
                while b.get(i) == Some(&b',') && digits(i + 1) == 3 {
                    text.push_str(&src[i + 1..i + 4]);
                    i += 4;
                }
            }
            if b.get(i) == Some(&b'.') {
                let n = digits(i + 1);
                text.push_str(&src[i..i + 1 + n]);
                i += 1 + n;
            }
            if matches!(b.get(i), Some(b'e' | b'E')) {
                let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
                let n = digits(i + 1 + sign);
                if n > 0 {
                    text.push_str(&src[i..i + 1 + sign + n]);
                    i += 1 + sign + n;
                }
            }
            out.push((Tok::Num(text.parse().map_err(|_| "Bad number".to_string())?), at..i));
            continue;
        }
        if c == '"' || c == '\'' {
            let mut s = String::new();
            let mut it = rest.char_indices().skip(1).peekable();
            let mut end = None;
            while let Some((k, ch)) = it.next() {
                if ch != c {
                    s.push(ch);
                } else if it.peek().is_some_and(|(_, n)| *n == c) {
                    s.push(c);
                    it.next();
                } else {
                    end = Some(k + 1);
                    break;
                }
            }
            i += end.ok_or("A quote is not closed")?;
            out.push((if c == '"' { Tok::Str(s) } else { Tok::Quoted(s) }, at..i));
            continue;
        }
        if rest.starts_with("#REF!") {
            i += 5;
            out.push((Tok::RefErr, at..i));
            continue;
        }
        if let Some((r, len)) = lex_ref(rest) {
            i += len;
            out.push((Tok::Ref(r, src[at..i].to_string()), at..i));
            continue;
        }
        if c == '$' {
            // "$A" begins an absolute column; otherwise it is the currency sign.
            let n = rest[1..].bytes().take_while(|c| c.is_ascii_alphabetic()).count();
            i += 1 + n;
            out.push((Tok::Ident(src[at..i].into()), at..i));
            continue;
        }
        if "€£¥₹".contains(c) {
            i += c.len_utf8();
            out.push((Tok::Ident(c.to_string()), at..i));
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '°' {
            let mut it = rest.char_indices().peekable();
            let mut len = 0;
            while let Some((k, ch)) = it.next() {
                let dot = ch == '.' && it.peek().is_some_and(|(_, n)| n.is_alphabetic());
                if !(ch.is_alphanumeric() || ch == '_' || ch == '°' || dot) {
                    break;
                }
                len = k + ch.len_utf8();
            }
            i += len;
            out.push((Tok::Ident(src[at..i].into()), at..i));
            continue;
        }
        let op = OPS.iter().find(|o| rest.starts_with(**o))
            .ok_or_else(|| format!("Did not expect '{c}'"))?;
        i += op.len();
        depth += i32::from(*op == "(") - i32::from(*op == ")");
        let op = match *op {
            "×" | "·" => "*",
            "÷" => "/",
            "−" => "-",
            "**" => "^",
            "==" => "=",
            "!=" => "<>",
            o => o,
        };
        out.push((Tok::Op(op), at..i));
    }
    out.push((Tok::End, src.len()..src.len()));
    Ok(out)
}

/// `$B$4`-style reference at the start of the text.
fn lex_ref(s: &str) -> Option<(CellRef, usize)> {
    let b = s.as_bytes();
    let mut i = 0;
    let abs_col = b.first() == Some(&b'$');
    i += usize::from(abs_col);
    let letters = b[i..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let col = col_number(s.get(i..i + letters)?)?;
    i += letters;
    let abs_row = b.get(i) == Some(&b'$');
    i += usize::from(abs_row);
    let digits = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    let row: u32 = s.get(i..i + digits)?.parse().ok()?;
    i += digits;
    let next = s[i..].chars().next();
    if next.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '(') {
        return None;
    }
    (row >= 1 && row - 1 <= MAX_ROW && col <= MAX_COL)
        .then_some((CellRef { row: row - 1, col, abs_row, abs_col }, i))
}

/// Dates written with digits: 2027-04-03 (optionally with a time), or in the region's order.
/// An impossible day such as 31/2/2027 is an error, so that it is not taken for a division.
fn lex_date(s: &str, opt: &Options) -> PResult<Option<(f64, usize)>> {
    match read_date(s, opt) {
        Some((Some(d), len)) => Ok(Some((d, len))),
        Some((None, _)) => Err("There is no such date".into()),
        None => Ok(None),
    }
}

/// None when this is not written like a date; an inner None when there is no such day.
fn read_date(s: &str, opt: &Options) -> Option<(Option<f64>, usize)> {
    let b = s.as_bytes();
    if !b[0].is_ascii_digit() {
        return None;
    }
    let mut nums = vec![];
    let mut lens = vec![];
    let mut seps = vec![];
    let mut i = 0;
    for k in 0..3 {
        let n = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 || n > 4 {
            return None;
        }
        nums.push(s[i..i + n].parse::<i64>().ok()?);
        lens.push(n);
        i += n;
        if k < 2 {
            seps.push(*b.get(i)?);
            i += 1;
        }
    }
    if seps[0] != seps[1] || b.get(i).is_some_and(|c| *c == seps[0] || c.is_ascii_alphanumeric()) {
        return None;
    }
    let sep = seps[0];
    if lens == [4, 2, 2] && sep == b'-' {
        let day = date::serial(nums[0], nums[1], nums[2]);
        let (t, n) = lex_time(&s[i..]).unwrap_or((0.0, 0));
        return Some((day.map(|d| d + t), i + n));
    }
    // With a leading "=" a slash is always division.
    if !opt.implicit || !(sep == b'/' || (b"-.".contains(&sep) && opt.date_pattern.contains(sep as char))) {
        return None;
    }
    let d = match lens[..] {
        [4, 1 | 2, 1 | 2] => date::serial(nums[0], nums[1], nums[2]),
        [1 | 2, 1 | 2, 4] => date::from_slashes(nums[0], nums[1], nums[2], opt.date_pattern),
        _ => return None,
    };
    Some((d, i))
}

fn lex_time(s: &str) -> Option<(f64, usize)> {
    let body = s.strip_prefix([' ', 'T'])?;
    let len = body.bytes().take_while(|c| c.is_ascii_digit() || *c == b':').count();
    let mut parts = body[..len].split(':').map(|p| (p.len() <= 2).then(|| p.parse::<f64>().ok())?);
    let (h, m, sec) = (parts.next()??, parts.next()??, parts.next().unwrap_or(Some(0.0))?);
    (parts.next().is_none() && h < 24.0 && m < 60.0 && sec < 60.0)
        .then_some(((h * 3600.0 + m * 60.0 + sec) / 86400.0, len + 1))
}

// ---------------------------------------------------------------- parser

struct Parser<'a> {
    toks: Vec<(Tok, Range<usize>)>,
    pos: usize,
    depth: u32,
    opt: &'a Options<'a>,
    refs: Vec<(Range<usize>, RefNode)>,
}

/// Parses `src` from byte offset `start` (which skips a leading `=`).
pub fn parse(src: &str, start: usize, opt: &Options) -> PResult<Parsed> {
    let toks = lex(src, start, opt)?;
    if toks.len() > 5000 {
        return Err("The formula is too long".into());
    }
    let local_dates = toks
        .iter()
        .filter(|(_, s)| !src[s.clone()].as_bytes().get(4).is_some_and(|c| *c == b'-'))
        .filter_map(|(t, s)| if let Tok::Date(d) = t { Some((s.clone(), *d)) } else { None })
        .collect();
    let mut p = Parser { toks, pos: 0, depth: 0, opt, refs: vec![] };
    let expr = p.expr()?;
    if *p.peek() != Tok::End {
        return Err(format!("Did not expect \"{}\"", &src[p.toks[p.pos].1.start..]));
    }
    // On its own a name like Q1, TRUE-ish words or a quoted phrase is a label.
    if opt.implicit && matches!(expr, Expr::Ref(_) | Expr::Str(_) | Expr::Call(..)) {
        let call = matches!(&expr, Expr::Call(_, _)) && src.trim_end().ends_with(')');
        if !call {
            return Err("Just a label".into());
        }
    }
    Ok(Parsed { expr, refs: p.refs, local_dates })
}

impl Parser<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].0
    }
    fn ahead(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].0
    }
    fn next(&mut self) -> Tok {
        let t = self.toks[self.pos].0.clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn eat(&mut self, op: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Op(o) if *o == op);
        if hit {
            self.next();
        }
        hit
    }
    fn is_word(t: &Tok, words: &[&str]) -> bool {
        matches!(t, Tok::Ident(s) if words.iter().any(|w| s.eq_ignore_ascii_case(w)))
    }

    fn expr(&mut self) -> PResult<Expr> {
        self.depth += 1;
        if self.depth > 64 {
            return Err("The formula is nested too deeply".into());
        }
        let mut e = self.comparison()?;
        while matches!(self.peek(), Tok::Op("->")) || Self::is_word(self.peek(), &["to", "in", "as"]) {
            self.next();
            let Some(u) = self.unit_expr(true) else {
                return Err("Expected a unit or currency to convert to".into());
            };
            e = Expr::Convert(Box::new(e), u);
        }
        self.depth -= 1;
        Ok(e)
    }

    fn comparison(&mut self) -> PResult<Expr> {
        let mut e = self.concat()?;
        loop {
            let op = match self.peek() {
                Tok::Op("=") => Op::Eq,
                Tok::Op("<>") => Op::Ne,
                Tok::Op("<") => Op::Lt,
                Tok::Op(">") => Op::Gt,
                Tok::Op("<=") => Op::Le,
                Tok::Op(">=") => Op::Ge,
                _ => return Ok(e),
            };
            self.next();
            e = Expr::Bin(op, Box::new(e), Box::new(self.concat()?));
        }
    }

    fn concat(&mut self) -> PResult<Expr> {
        let mut e = self.sum()?;
        while self.eat("&") {
            e = Expr::Bin(Op::Concat, Box::new(e), Box::new(self.sum()?));
        }
        Ok(e)
    }

    fn sum(&mut self) -> PResult<Expr> {
        let mut e = self.product()?;
        loop {
            let op = if self.eat("+") {
                Op::Add
            } else if self.eat("-") {
                Op::Sub
            } else {
                return Ok(e);
            };
            e = Expr::Bin(op, Box::new(e), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> PResult<Expr> {
        let mut e = self.unary()?;
        loop {
            let op = if self.eat("*") {
                Op::Mul
            } else if self.eat("/") {
                Op::Div
            } else {
                return Ok(e);
            };
            e = Expr::Bin(op, Box::new(e), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> PResult<Expr> {
        let mut negative = false;
        loop {
            if self.eat("-") {
                negative = !negative;
            } else if !self.eat("+") {
                break;
            }
        }
        let e = self.power()?;
        Ok(if negative { Expr::Neg(Box::new(e)) } else { e })
    }

    fn power(&mut self) -> PResult<Expr> {
        let base = self.postfix()?;
        if !self.eat("^") {
            return Ok(base);
        }
        // Right-associative, and the exponent may be negative: 2^-3.
        self.depth += 1;
        if self.depth > 64 {
            return Err("The formula is nested too deeply".into());
        }
        let exp = self.unary()?;
        self.depth -= 1;
        Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exp)))
    }

    fn postfix(&mut self) -> PResult<Expr> {
        let bare_number = matches!(self.peek(), Tok::Num(_));
        let mut e = self.primary()?;
        if let Some(u) = self.attached_unit(bare_number) {
            e = Expr::Quantity(Box::new(e), u.clone());
            // 5 ft 3 in
            while let (true, Tok::Num(n), Tok::Ident(name)) = (bare_number, self.peek().clone(), self.ahead(1).clone()) {
                match units::find(&name) {
                    Some(v) if v.dim() == u.dim() => {
                        self.pos += 2;
                        let part = Expr::Quantity(Box::new(Expr::Num(n)), v);
                        e = Expr::Bin(Op::Add, Box::new(e), Box::new(part));
                    }
                    _ => break,
                }
            }
        }
        while self.eat("%") {
            e = Expr::Quantity(Box::new(e), units::find("%").unwrap());
        }
        if Self::is_word(self.peek(), &["of"]) {
            self.next();
            e = Expr::Bin(Op::Mul, Box::new(e), Box::new(self.unary()?));
        }
        Ok(e)
    }

    /// A unit written directly after a value, as in `5 km/h` or `(2+3) kg`.
    fn attached_unit(&mut self, after_number: bool) -> Option<Unit> {
        match self.peek() {
            Tok::Ident(_) => {}
            Tok::Ref(..) if after_number => {}
            _ => return None,
        }
        if Self::is_word(self.peek(), &["to", "as", "of"]) {
            return None;
        }
        if Self::is_word(self.peek(), &["in"]) {
            // "5 in" is inches, "5 ft in cm" is a conversion, "5 in in cm" is both.
            let next = self.ahead(1);
            let converts = matches!(next, Tok::Ident(n) if units::find(n).is_some())
                && !(after_number && Self::is_word(next, &["in"]));
            if converts || !after_number {
                return None;
            }
        }
        self.unit_expr(false)
    }

    /// `target` is true after "to", where `m2` can only be a unit.
    fn unit_expr(&mut self, target: bool) -> Option<Unit> {
        let first = self.unit_atom(true)?;
        let mut parts = first.0;
        loop {
            let sign = match self.peek() {
                Tok::Op("/") => -1,
                Tok::Op("*") => 1,
                _ => break,
            };
            self.pos += 1;
            match self.unit_atom(target) {
                Some(u) => parts.extend(u.pow(sign).0),
                None => {
                    self.pos -= 1;
                    break;
                }
            }
        }
        Some(Unit(parts))
    }

    fn unit_atom(&mut self, allow_ref: bool) -> Option<Unit> {
        let name = match self.peek() {
            Tok::Ident(s) => s.clone(),
            Tok::Ref(_, raw) if allow_ref => raw.clone(),
            Tok::Op("%") if allow_ref => "%".into(),
            _ => return None,
        };
        if matches!(self.ahead(1), Tok::Op("(" | "!")) {
            return None;
        }
        let u = units::find(&name)?;
        self.next();
        if matches!(self.peek(), Tok::Op("^")) {
            if let Tok::Num(n) = *self.ahead(1) {
                if n.fract() == 0.0 && (1.0..10.0).contains(&n) {
                    self.pos += 2;
                    return Some(u.pow(n as i32));
                }
            }
        }
        Some(u)
    }

    fn primary(&mut self) -> PResult<Expr> {
        let at = self.pos;
        match self.next() {
            Tok::Num(n) => {
                // 12 Mar 2027
                if let (Tok::Ident(m), Tok::Num(y)) = (self.peek().clone(), self.ahead(1).clone()) {
                    if let Some(d) = date::month_number(&m).and_then(|m| word_date(n, m, y)) {
                        self.pos += 2;
                        return Ok(Expr::Date(d));
                    }
                }
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Date(d) => Ok(Expr::Date(d)),
            Tok::RefErr => Ok(Expr::RefError),
            Tok::Op("(") => {
                let e = self.expr()?;
                self.close()?;
                Ok(e)
            }
            Tok::Quoted(name) if self.eat("!") => self.sheet_ref(at, name),
            Tok::Ref(_, raw) if matches!(self.peek(), Tok::Op("!")) => {
                self.next();
                self.sheet_ref(at, raw)
            }
            Tok::Ref(r, _) => self.reference(at, None, r),
            Tok::Ident(name) => self.ident(at, name),
            Tok::End => Err("The formula is not finished".into()),
            Tok::Op(o) => Err(format!("Did not expect \"{o}\"")),
            Tok::Quoted(_) => Err("Use double quotes for text".into()),
        }
    }

    fn close(&mut self) -> PResult<()> {
        // Like other spreadsheets, forgive a missing final parenthesis.
        if self.eat(")") || (!self.opt.implicit && *self.peek() == Tok::End) {
            Ok(())
        } else {
            Err("Missing \")\"".into())
        }
    }

    fn ident(&mut self, at: usize, name: String) -> PResult<Expr> {
        if self.eat("!") {
            return self.sheet_ref(at, name);
        }
        if self.eat("(") {
            if self.opt.implicit && !(self.opt.is_function)(&name) {
                return Err(format!("Unknown function {name}"));
            }
            let mut args = vec![];
            if !self.eat(")") {
                loop {
                    if matches!(self.peek(), Tok::Op("," | ";" | ")")) {
                        args.push(Expr::Missing);
                    } else {
                        args.push(self.expr()?);
                    }
                    if !(self.eat(",") || self.eat(";")) {
                        break;
                    }
                }
                self.close()?;
            }
            return Ok(Expr::Call(name, args));
        }
        if let (Some(m), Tok::Num(d)) = (date::month_number(&name), self.peek().clone()) {
            // Mar 12, 2027
            let skip = usize::from(matches!(self.ahead(1), Tok::Op(",")));
            if let Tok::Num(y) = *self.ahead(1 + skip) {
                if let Some(s) = word_date(d, m, y) {
                    self.pos += 2 + skip;
                    return Ok(Expr::Date(s));
                }
            }
        }
        if let Tok::Num(n) = *self.peek() {
            // $5 or €5
            if name.chars().all(|c| "$€£¥₹".contains(c)) {
                self.next();
                return Ok(Expr::Quantity(Box::new(Expr::Num(n)), units::find(&name).unwrap()));
            }
        }
        if let (Some(a), Tok::Op(":"), Tok::Ident(end)) =
            (column(&name), self.peek().clone(), self.ahead(1).clone())
        {
            if let Some(b) = column(&end) {
                self.pos += 2;
                let (a, b) = if a.col <= b.col { (a, b) } else { (b, a) };
                let node = RefNode { sheet: None, a, b: Some(b), cols: true };
                return Ok(self.push_ref(at, node));
            }
        }
        match name.to_ascii_lowercase().as_str() {
            "true" => Ok(Expr::Bool(true)),
            "false" => Ok(Expr::Bool(false)),
            "pi" | "π" => Ok(Expr::Call("PI".into(), vec![])),
            "e" => Ok(Expr::Call("E".into(), vec![])),
            _ if self.opt.implicit => Err(format!("Unknown name {name}")),
            _ => Ok(Expr::Name(name)),
        }
    }

    fn sheet_ref(&mut self, at: usize, sheet: String) -> PResult<Expr> {
        match self.next() {
            Tok::Ref(r, _) => self.reference(at, Some(sheet), r),
            Tok::RefErr => Ok(Expr::RefError),
            Tok::Ident(a) => {
                if let (Some(a), true) = (column(&a), self.eat(":")) {
                    if let Tok::Ident(b) = self.next() {
                        if let Some(b) = column(&b) {
                            let node = RefNode { sheet: Some(sheet), a, b: Some(b), cols: true };
                            return Ok(self.push_ref(at, node));
                        }
                    }
                }
                Err("Expected a cell after \"!\"".into())
            }
            _ => Err("Expected a cell after \"!\"".into()),
        }
    }

    fn reference(&mut self, at: usize, sheet: Option<String>, mut a: CellRef) -> PResult<Expr> {
        let mut b = None;
        if self.eat(":") {
            let Tok::Ref(mut end, _) = self.next() else {
                return Err("Expected a cell after \":\"".into());
            };
            // Keep the corners in order, so B3:A1 works.
            if a.row > end.row {
                std::mem::swap(&mut a.row, &mut end.row);
                std::mem::swap(&mut a.abs_row, &mut end.abs_row);
            }
            if a.col > end.col {
                std::mem::swap(&mut a.col, &mut end.col);
                std::mem::swap(&mut a.abs_col, &mut end.abs_col);
            }
            b = Some(end);
        }
        Ok(self.push_ref(at, RefNode { sheet, a, b, cols: false }))
    }

    fn push_ref(&mut self, at: usize, node: RefNode) -> Expr {
        let span = self.toks[at].1.start..self.toks[self.pos - 1].1.end;
        // At the very end the cursor does not move past the last token.
        self.refs.push((span, node.clone()));
        Expr::Ref(node)
    }
}

fn column(name: &str) -> Option<CellRef> {
    let bare = name.strip_prefix('$');
    Some(CellRef {
        row: 0,
        col: col_number(bare.unwrap_or(name))?,
        abs_row: false,
        abs_col: bare.is_some(),
    })
}

fn word_date(d: f64, m: i64, y: f64) -> Option<f64> {
    (d.fract() == 0.0 && y.fract() == 0.0 && y >= 1000.0)
        .then(|| date::serial(y as i64, m, d as i64))?
}
