//! Evaluates expression trees.

use crate::book::Book;
use crate::date;
use crate::functions;
use crate::parser::{Expr, Op, RefNode, MAX_ROW};
use crate::units::{self, Unit};
use crate::value::{err, CalcError, Res, Value};
use std::cmp::Ordering;

/// Evaluates in the context of one tab; references without a tab name point into it.
#[derive(Clone, Copy)]
pub struct Eval<'a> {
    pub book: &'a Book,
    pub tab: i64,
    /// The cell being computed, when there is one.
    pub at: Option<(u32, u32)>,
}

impl Eval<'_> {
    /// Evaluates to a single value.
    pub fn scalar(&self, e: &Expr) -> Res {
        single(self.eval(e)?)
    }

    pub fn eval(&self, e: &Expr) -> Res {
        let level = self.book.level.get();
        self.book.level.set(level + 1);
        let v = crate::book::with_stack(|| self.step(e));
        self.book.level.set(level);
        v
    }

    fn step(&self, e: &Expr) -> Res {
        match e {
            Expr::Num(n) => Ok(Value::num(*n)),
            Expr::Str(s) => Ok(Value::Text(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Date(d) => Ok(Value::Date(*d)),
            Expr::Missing => Ok(Value::Empty),
            Expr::RefError => err("#REF!", "This formula used a cell that was deleted"),
            Expr::Name(n) => err("#NAME?", format!("Unknown name {n}. Put text in double quotes")),
            Expr::Ref(r) => self.reference(r),
            Expr::Neg(e) => match self.scalar(e)? {
                Value::Num(n, u) => Ok(Value::Num(-n, u)),
                v => Ok(Value::num(-number(&v)?)),
            },
            Expr::Bin(..) => {
                // A long sum is a deep tree that leans left. Following it here saves stack.
                let mut rest = vec![];
                let mut first = e;
                while let Expr::Bin(op, a, b) = first {
                    rest.push((*op, b));
                    first = a;
                }
                let mut v = self.scalar(first)?;
                for (op, b) in rest.into_iter().rev() {
                    v = single(self.binary(op, v, self.scalar(b)?)?)?;
                }
                Ok(v)
            }
            Expr::Quantity(e, u) => match self.scalar(e)? {
                Value::Num(n, old) if old.is_none() => Ok(Value::Num(n, u.clone())),
                Value::Num(..) => err("#UNIT!", "This value already has a unit. Use \"to\" to convert it"),
                v => Ok(Value::Num(number(&v)?, u.clone())),
            },
            Expr::Convert(e, u) => match self.scalar(e)? {
                Value::Num(n, from) => Ok(Value::Num(units::convert(n, &from, u, self.book.rates())?, u.clone())),
                _ => err("#UNIT!", "Only numbers with a unit can be converted"),
            },
            Expr::Call(name, args) => functions::call(self, name, args),
        }
    }

    pub fn tab_of(&self, r: &RefNode) -> Result<i64, CalcError> {
        match &r.sheet {
            None => Ok(self.tab),
            Some(name) => match self.book.tab_named(name) {
                Some(t) => Ok(t.id),
                None => err("#REF!", format!("There is no tab called {name}")),
            },
        }
    }

    fn reference(&self, r: &RefNode) -> Res {
        let tab = self.tab_of(r)?;
        let Some(b) = r.b else {
            return match self.book.value(tab, r.a.row, r.a.col) {
                Value::Err(e) => Err(e),
                v => Ok(v),
            };
        };
        // Empty cells past the data cannot change a result, so stop at the last used cell.
        let (rows, cols) = self.book.extent(tab);
        let last_row = if r.cols { MAX_ROW } else { b.row }.min(rows.max(r.a.row + 1) - 1);
        let last_col = b.col.min(cols.max(r.a.col + 1) - 1);
        let first_row = if r.cols { 0 } else { r.a.row };
        if (last_row - first_row + 1) as u64 * (last_col - r.a.col + 1) as u64 > 3_000_000 {
            return err("#NUM!", "This range is too large");
        }
        Ok(Value::Arr(
            (first_row..=last_row)
                .map(|row| (r.a.col..=last_col).map(|col| self.book.value(tab, row, col)).collect())
                .collect(),
        ))
    }

    pub fn binary(&self, op: Op, a: Value, b: Value) -> Res {
        match op {
            Op::Concat => {
                let f = self.book.date_format();
                Ok(Value::Text(a.display(f) + &b.display(f)))
            }
            Op::Eq => Ok(Value::Bool(self.equal(&a, &b)?)),
            Op::Ne => Ok(Value::Bool(!self.equal(&a, &b)?)),
            Op::Lt => Ok(Value::Bool(self.compare(&a, &b)?.is_lt())),
            Op::Gt => Ok(Value::Bool(self.compare(&a, &b)?.is_gt())),
            Op::Le => Ok(Value::Bool(self.compare(&a, &b)?.is_le())),
            Op::Ge => Ok(Value::Bool(self.compare(&a, &b)?.is_ge())),
            Op::Add => self.add(a, b, 1.0),
            Op::Sub => self.add(a, b, -1.0),
            Op::Mul => self.multiply(a, b, 1),
            Op::Div => self.multiply(a, b, -1),
            Op::Pow => {
                let (n, u) = quantity(&a)?;
                let p = number(&b)?;
                let (n, u) = if u.is_percent() { (n / 100.0, Unit::none()) } else { (n, u) };
                if !u.is_none() && (p.fract() != 0.0 || p.abs() > 9.0) {
                    return err("#UNIT!", "A value with a unit needs a small whole-number power");
                }
                finite(n.powf(p), u.pow(p as i32))
            }
        }
    }

    pub fn add(&self, a: Value, b: Value, sign: f64) -> Res {
        match (&a, &b) {
            (Value::Date(x), Value::Date(y)) if sign < 0.0 => Ok(Value::Num(x - y, units::find("days").unwrap())),
            (Value::Date(_), Value::Date(_)) => err("#VALUE!", "Two dates cannot be added. Subtract them to get days"),
            (Value::Date(d), _) => self.shift_date(*d, &b, sign),
            (_, Value::Date(d)) if sign > 0.0 => self.shift_date(*d, &a, 1.0),
            _ => {
                let (x, u) = quantity(&a)?;
                let (y, v) = quantity(&b)?;
                if u == v {
                    return finite(x + sign * y, u);
                }
                // A plain number takes on the other side's unit: 210 AUD + 5.
                if u.is_none() && !v.is_percent() {
                    return finite(x + sign * y, v);
                }
                if v.is_none() && !u.is_percent() {
                    return finite(x + sign * y, u);
                }
                if u.is_percent() || v.is_percent() {
                    let plain = Unit::none();
                    if u.is_percent() && v.is_none() || v.is_percent() && u.is_none() {
                        let x = units::convert(x, &u, &plain, self.book.rates())?;
                        return finite(x + sign * units::convert(y, &v, &plain, self.book.rates())?, plain);
                    }
                }
                let y = units::convert(y, &v, &u, self.book.rates())?;
                finite(x + sign * y, u)
            }
        }
    }

    fn shift_date(&self, d: f64, by: &Value, sign: f64) -> Res {
        let (n, u) = quantity(by)?;
        let out = if u.is_none() {
            d + sign * n
        } else if let (Some(months), true) = (u.calendar_months(), n.fract() == 0.0) {
            date::add_months(d, (sign * n * months) as i64).unwrap_or(f64::NAN)
        } else {
            let days = units::find("days").unwrap();
            d + sign * units::convert(n, &u, &days, self.book.rates())?
        };
        if (1.0..2958466.0).contains(&out) {
            Ok(Value::Date(out))
        } else {
            err("#NUM!", "The date is out of range")
        }
    }

    fn multiply(&self, a: Value, b: Value, sign: i32) -> Res {
        let plain = |(n, u): (f64, Unit)| if u.is_percent() { (n / 100.0, Unit::none()) } else { (n, u) };
        let (x, u) = plain(quantity(&a)?);
        let (y, v) = plain(quantity(&b)?);
        if sign < 0 && y == 0.0 {
            return err("#DIV/0!", "Cannot divide by zero");
        }
        let (n, u) = units::multiply((x, &u), (y, &v), sign, self.book.rates())?;
        finite(n, u)
    }

    pub fn equal(&self, a: &Value, b: &Value) -> Result<bool, CalcError> {
        use Value::*;
        Ok(match (a, b) {
            (Empty, Text(s)) | (Text(s), Empty) => s.is_empty(),
            (Text(_), Num(..) | Date(_) | Bool(_)) | (Num(..) | Date(_) | Bool(_), Text(_)) => false,
            _ => self.compare(a, b)?.is_eq(),
        })
    }

    /// Numbers sort before text, which sorts before true/false, as in other spreadsheets.
    pub fn compare(&self, a: &Value, b: &Value) -> Result<Ordering, CalcError> {
        use Value::*;
        let rank = |v: &Value| match v {
            Empty => 0,
            Num(..) | Date(_) => 1,
            Text(_) => 2,
            _ => 3,
        };
        for v in [a, b] {
            if let Err(e) = v {
                return Result::Err(e.clone());
            }
        }
        match (a, b) {
            (Text(x), Text(y)) => Ok(x.to_lowercase().cmp(&y.to_lowercase())),
            (Bool(x), Bool(y)) => Ok(x.cmp(y)),
            (Empty, Text(y)) => Ok("".cmp(y.as_str())),
            (Text(x), Empty) => Ok(x.as_str().cmp("")),
            _ if rank(a) > 1 || rank(b) > 1 => Ok(rank(a).cmp(&rank(b))),
            _ => {
                let (x, u) = quantity(a)?;
                let (mut y, v) = quantity(b)?;
                let mut x = x;
                if u != v && !u.is_none() && !v.is_none() {
                    y = units::convert(y, &v, &u, self.book.rates())?;
                } else if u.is_percent() && v.is_none() {
                    x /= 100.0;
                } else if v.is_percent() && u.is_none() {
                    y /= 100.0;
                }
                // Compare as displayed precision does, so 0.1+0.2 equals 0.3.
                Ok(crate::value::tidy(x).total_cmp(&crate::value::tidy(y)))
            }
        }
    }
}

pub fn single(v: Value) -> Res {
    match v {
        Value::Arr(mut rows) if rows.len() == 1 && rows[0].len() == 1 => single(rows.remove(0).remove(0)),
        Value::Arr(_) => err("#VALUE!", "Expected one cell here, not a range"),
        Value::Err(e) => Err(e),
        v => Ok(v),
    }
}

pub fn finite(n: f64, u: Unit) -> Res {
    if n.is_finite() {
        Ok(Value::Num(n, u))
    } else {
        err("#NUM!", "The result is too large or is not a real number")
    }
}

/// The value as an amount with a unit.
pub fn quantity(v: &Value) -> Result<(f64, Unit), CalcError> {
    match v {
        Value::Num(n, u) => Ok((*n, u.clone())),
        v => Ok((number(v)?, Unit::none())),
    }
}

/// The value as a plain number. Units are dropped; percentages become fractions.
pub fn number(v: &Value) -> Result<f64, CalcError> {
    match v {
        Value::Empty => Ok(0.0),
        Value::Num(n, u) if u.is_percent() => Ok(n / 100.0),
        Value::Num(n, _) | Value::Date(n) => Ok(*n),
        Value::Bool(b) => Ok(f64::from(u8::from(*b))),
        Value::Text(s) => match s.trim().parse::<f64>() {
            Ok(n) if n.is_finite() => Ok(n),
            _ => err("#VALUE!", format!("\"{s}\" is not a number")),
        },
        Value::Err(e) => Err(e.clone()),
        Value::Arr(_) => err("#VALUE!", "Expected one cell here, not a range"),
    }
}

pub fn truthy(v: &Value) -> Result<bool, CalcError> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Text(s) if s.eq_ignore_ascii_case("true") => Ok(true),
        Value::Text(s) if s.eq_ignore_ascii_case("false") || s.is_empty() => Ok(false),
        v => Ok(number(v)? != 0.0),
    }
}
