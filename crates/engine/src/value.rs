//! Values a cell can hold, and how they are displayed.

use crate::date;
use crate::units::{self, Unit};

#[derive(Clone, Debug, PartialEq)]
pub struct CalcError {
    /// Short code shown in the cell, like `#DIV/0!`.
    pub code: &'static str,
    /// Plain explanation shown on hover and to agents.
    pub msg: String,
}

pub fn err<T>(code: &'static str, msg: impl Into<String>) -> Result<T, CalcError> {
    Err(CalcError { code, msg: msg.into() })
}

pub type Res = Result<Value, CalcError>;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Empty,
    /// A number with an optional unit (an empty unit means a plain number).
    Num(f64, Unit),
    Text(String),
    Bool(bool),
    /// Days since 1899-12-30, the spreadsheet convention. The fraction is the time of day.
    Date(f64),
    Err(CalcError),
    /// Only exists while evaluating; a cell never stores one.
    Arr(Vec<Vec<Value>>),
}

impl Value {
    pub fn num(n: f64) -> Value {
        Value::Num(n, Unit::none())
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Value::Empty => "empty",
            Value::Num(..) => "number",
            Value::Text(_) => "text",
            Value::Bool(_) => "bool",
            Value::Date(_) => "date",
            Value::Err(_) => "error",
            Value::Arr(_) => "range",
        }
    }

    pub fn display(&self, date_fmt: &str) -> String {
        match self {
            Value::Empty => String::new(),
            Value::Num(n, u) => display_num(*n, u),
            Value::Text(s) => s.clone(),
            Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
            Value::Date(d) => date::format(*d, date_fmt),
            Value::Err(e) => e.code.into(),
            Value::Arr(rows) => rows
                .iter()
                .map(|r| r.iter().map(|v| v.display(date_fmt)).collect::<Vec<_>>().join(", "))
                .collect::<Vec<_>>()
                .join("; "),
        }
    }

    /// Full-precision machine-readable value for agents and scripts.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{json, Value as J};
        match self {
            Value::Empty => J::Null,
            Value::Num(n, _) => json!(tidy(*n)),
            Value::Text(s) => json!(s),
            Value::Bool(b) => json!(b),
            Value::Date(d) => json!(date::to_iso(*d)),
            Value::Err(e) => json!(e.code),
            Value::Arr(rows) => J::Array(
                rows.iter().map(|r| J::Array(r.iter().map(|v| v.to_json()).collect())).collect(),
            ),
        }
    }
}

/// Removes binary floating point noise, so that 0.1+0.2 is 0.3.
pub fn tidy(n: f64) -> f64 {
    if n == 0.0 || !n.is_finite() {
        return if n == 0.0 { 0.0 } else { n };
    }
    format!("{n:.14e}").parse().unwrap_or(n)
}

fn display_num(n: f64, unit: &Unit) -> String {
    if unit.is_none() {
        return plain(n);
    }
    if unit.is_percent() {
        return format!("{}%", plain(n));
    }
    let name = unit.label(n);
    if let Some(code) = unit.currency() {
        let decimals = if units::ZERO_DECIMAL.contains(&code) { 0 } else { 2 };
        // Tiny amounts (an exchange rate, say) would otherwise be shown as 0.00.
        let text = if n != 0.0 && n.abs() < 0.01 { sig(n, 4) } else { grouped(n, decimals) };
        return format!("{text} {name}");
    }
    let text = if n != 0.0 && n.abs() < 1.0 { sig(n, 4) } else { trim(format!("{n:.4}")) };
    let text = if n.abs() >= 1e15 { sci(n) } else { text };
    format!("{text} {name}")
}

/// Plain numbers: up to 12 significant digits, no thousands separators (so years look right).
pub fn plain(n: f64) -> String {
    if !n.is_finite() {
        return "#NUM!".into();
    }
    let a = n.abs();
    if a != 0.0 && !(1e-6..1e15).contains(&a) {
        return sci(n);
    }
    sig(n, 12)
}

fn sig(n: f64, digits: i32) -> String {
    if n == 0.0 {
        return "0".into();
    }
    let mag = n.abs().log10().floor() as i32;
    if mag < -9 {
        return sci(n);
    }
    let decimals = (digits - 1 - mag).clamp(0, 20) as usize;
    trim(format!("{n:.decimals$}"))
}

fn sci(n: f64) -> String {
    let s = format!("{n:.8e}");
    let (m, e) = s.split_once('e').unwrap();
    format!("{}e{}", trim(m.to_string()), e)
}

fn trim(s: String) -> String {
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if s == "-0" { "0".into() } else { s }
}

fn grouped(n: f64, decimals: usize) -> String {
    // Nudge by a relative hair so that 1.005 rounds the way people expect.
    let s = format!("{:.*}", decimals, n + n.signum() * n.abs() * 1e-14);
    let (sign, body) = match s.strip_prefix('-') {
        Some(b) if b.bytes().any(|c| (b'1'..=b'9').contains(&c)) => ("-", b),
        Some(b) => ("", b),
        None => ("", s.as_str()),
    };
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if frac.is_empty() { format!("{sign}{out}") } else { format!("{sign}{out}.{frac}") }
}
