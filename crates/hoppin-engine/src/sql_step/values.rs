//! Values between Hoppin and SQLite, and the functions the query calls.
//!
//! SQLite has no exact decimals, only binary floats. A decimal of up to 15
//! significant digits has a float of its own, though, and reading that float
//! back in its shortest form gives the decimal again. So decimals are kept
//! as floats, compared, sorted and grouped as such, but never calculated
//! with as such: every calculation goes through [`crate::expr`] or the exact
//! sums below. A result that needs more digits is an error, not a rounded
//! amount.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hoppin_core::data::{DataType, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use rusqlite::Connection;
use rusqlite::functions::{Aggregate, Context, FunctionFlags, WindowAggregate};
use rusqlite::types::{Value as Sql, ValueRef};
use rust_decimal::Decimal;

use crate::expr::{self, Expr};
use crate::transform::cast;

/// Digits every decimal keeps in a 64-bit float.
const DIGITS: usize = 15;

fn failed(e: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(e.into().into())
}

/// The digits of a plain decimal without zeros at either end.
fn significant(d: &str) -> usize {
    let digits: String = d.chars().filter(char::is_ascii_digit).collect();
    digits.trim_matches('0').len()
}

/// A plain decimal as SQLite keeps it. `rounded`: the value is a quotient or
/// the like, so digits past the 15th are rounded away.
fn decimal(d: &str, rounded: bool) -> Result<Sql, String> {
    if significant(d) <= DIGITS {
        let f: f64 = d.parse().map_err(|_| format!("`{d}` is not a number"))?;
        // One zero, not two.
        return Ok(Sql::Real(if f == 0.0 { 0.0 } else { f }));
    }
    let (int, frac) = d.split_once('.').unwrap_or((d, ""));
    if frac.bytes().all(|b| b == b'0')
        && let Ok(i) = int.parse::<i64>()
    {
        return Ok(Sql::Integer(i));
    }
    if rounded
        && let Some(r) = d
            .parse::<Decimal>()
            .ok()
            .and_then(|x| x.round_sf(DIGITS as u32))
    {
        return decimal(&r.normalize().to_string(), false);
    }
    Err(format!(
        "`{d}` has more than {DIGITS} digits, too many for the sql step to keep exactly; round \
         it inside the same calculation, or cast the column to text if it is a code"
    ))
}

/// A value of a column of type `ty` as SQLite keeps it.
pub(super) fn to_sql(v: Value, ty: DataType, rounded: bool) -> Result<Sql, String> {
    let v = expr::conform_into(v, ty);
    Ok(match (v, ty) {
        (Value::Null, _) => Sql::Null,
        (Value::Bool(b), DataType::Boolean) => Sql::Integer(b.into()),
        (Value::Int(i), DataType::Integer) => Sql::Integer(i),
        (Value::Decimal(d), DataType::Decimal { .. }) => decimal(&d, rounded)?,
        (Value::Float(f), DataType::Float) if f.is_nan() => {
            return Err("NaN (not a number) cannot be used in SQL".into());
        }
        (Value::Float(f), DataType::Float) => Sql::Real(f),
        (Value::Text(t), DataType::String) => Sql::Text(t),
        (v @ Value::Date(_), DataType::Date) | (v @ Value::Timestamp(_), DataType::Timestamp) => {
            Sql::Text(v.to_string())
        }
        (v, ty) => return Err(format!("`{v}` is not a valid {ty}")),
    })
}

/// `d` with zeros up to `scale` decimal places.
fn padded(mut d: String, scale: u32) -> String {
    let have = d.split_once('.').map_or(0, |(_, f)| f.len());
    let want = scale as usize;
    if have < want {
        if have == 0 {
            d.push('.');
        }
        d.extend(std::iter::repeat_n('0', want - have));
    }
    d
}

/// Most decimal places in the values loaded: amounts read as `120.50` come
/// out with two places again.
#[derive(Clone, Default)]
pub(super) struct Places(Arc<AtomicU32>);

impl Places {
    pub(super) fn see(&self, v: &Value) {
        if let Value::Decimal(d) = v
            && let Some((_, frac)) = d.split_once('.')
        {
            self.0.fetch_max(frac.len() as u32, Ordering::Relaxed);
        }
    }

    fn of(&self, scale: u8) -> u32 {
        self.0.load(Ordering::Relaxed).min(scale.into())
    }
}

/// A value of type `ty` read back from SQLite.
pub(super) fn from_sql(v: ValueRef<'_>, ty: DataType, places: &Places) -> Result<Value, String> {
    let text = |t: &[u8]| {
        std::str::from_utf8(t)
            .map(str::to_string)
            .map_err(|_| "text that is not UTF-8".to_string())
    };
    Ok(match (v, ty) {
        (ValueRef::Null, _) => Value::Null,
        (ValueRef::Integer(i), DataType::Integer) => Value::Int(i),
        (ValueRef::Integer(i), DataType::Boolean) => Value::Bool(i != 0),
        (ValueRef::Integer(i), DataType::Decimal { scale, .. }) => {
            Value::Decimal(padded(i.to_string(), places.of(scale)))
        }
        (ValueRef::Real(f), DataType::Decimal { scale, .. }) => {
            Value::Decimal(padded(f.to_string(), places.of(scale)))
        }
        (ValueRef::Integer(i), DataType::Float) => Value::Float(i as f64),
        (ValueRef::Real(f), DataType::Float) => Value::Float(f),
        (ValueRef::Text(t), DataType::String) => Value::Text(text(t)?),
        (ValueRef::Text(t), DataType::Date) => {
            let t = text(t)?;
            Value::Date(parse_date(&t).ok_or_else(|| format!("`{t}` is not a date"))?)
        }
        (ValueRef::Text(t), DataType::Timestamp) => {
            let t = text(t)?;
            Value::Timestamp(parse_timestamp(&t).ok_or_else(|| format!("`{t}` is not a time"))?)
        }
        (v, ty) => return Err(format!("a value of type {} is not {ty}", v.data_type())),
    })
}

/// A calculation in the query, done by [`crate::expr`].
#[derive(Debug, Clone)]
pub(super) struct Calc {
    /// Its columns are the arguments of the call.
    pub expr: Expr,
    pub args: Vec<DataType>,
    /// Name of each argument in `expr`, and as written in the query.
    pub names: Vec<(String, String)>,
    pub ty: DataType,
    /// For messages: the SQL as written.
    pub label: String,
}

/// A message of [`crate::expr`] with the names of the query.
pub(super) fn name_columns(mut m: String, names: &[(String, String)]) -> String {
    for (name, label) in names.iter().filter(|n| !n.1.is_empty()) {
        m = m.replace(&format!("`{name}`"), &format!("`{label}`"));
    }
    m
}

/// A conversion in the query.
#[derive(Debug, Clone)]
pub(super) struct Conversion {
    pub from: DataType,
    pub to: DataType,
    /// `TRY_CAST`: NULL for a value that does not convert.
    pub lenient: bool,
    pub label: String,
}

/// Whether the digits of the result are cut somewhere anyway (a quotient),
/// so that 15 of them are as good as 28.
fn cut(e: &Expr) -> bool {
    match e {
        Expr::Arith(_, expr::Arith::Div, _) => true,
        Expr::Arith(a, _, b) => cut(a) || cut(b),
        Expr::Neg(a) => cut(a),
        Expr::Bind(_, args, body) => cut(body) || args.iter().any(|a| cut(&a.1)),
        Expr::Case(arms, other) => {
            arms.iter().any(|(_, v)| cut(v)) || other.as_ref().is_some_and(|e| cut(e))
        }
        Expr::Call(f, args) => match f.name() {
            "power" | "random" => true,
            "abs" | "coalesce" | "null_if" | "if" | "if_error" | "mod" => args.iter().any(cut),
            _ => false,
        },
        _ => false,
    }
}

/// An exact sum. SQLite's own adds floats.
#[derive(Default)]
struct Sum {
    /// In units of 10^-10.
    small: i128,
    /// What has more places.
    rest: Decimal,
    /// Values that were decimals.
    decimals: i64,
    count: i64,
}

const SMALL_PLACES: u32 = 10;

impl Sum {
    fn add(&mut self, v: ValueRef<'_>, sign: i64) -> Result<(), String> {
        let units = 10i128.pow(SMALL_PLACES);
        match v {
            ValueRef::Null => return Ok(()),
            ValueRef::Integer(i) => self.small += i128::from(i) * units * i128::from(sign),
            ValueRef::Real(f) => {
                self.decimals += sign;
                match scaled(f) {
                    Some(n) => self.small += n * i128::from(sign),
                    None => {
                        let d: Decimal = f
                            .to_string()
                            .parse()
                            .map_err(|_| format!("`{f}` cannot be added exactly"))?;
                        self.rest = expr::exact_add(self.rest, d * Decimal::from(sign))
                            .ok_or("the sum has more digits than can be kept")?;
                    }
                }
            }
            _ => return Err("only numbers can be added".into()),
        }
        self.count += sign;
        Ok(())
    }

    fn total(&self) -> Result<Decimal, String> {
        let long = || "the sum has more digits than can be kept".to_string();
        let mut n = self.small;
        let mut places = SMALL_PLACES;
        while places > 0 && n % 10 == 0 {
            n /= 10;
            places -= 1;
        }
        let small = Decimal::try_from_i128_with_scale(n, places).map_err(|_| long())?;
        expr::exact_add(small, self.rest).ok_or_else(long)
    }

    fn sum(&self) -> Result<Sql, String> {
        if self.count == 0 {
            return Ok(Sql::Null);
        }
        let d = self.total()?.normalize().to_string();
        if self.decimals == 0 {
            return d
                .parse()
                .map(Sql::Integer)
                .map_err(|_| format!("sum(): {d} is too large for a whole number (64 bits)"));
        }
        decimal(&d, false).map_err(|e| format!("sum(): {e}"))
    }

    fn average(&self) -> Result<Sql, String> {
        if self.count == 0 {
            return Ok(Sql::Null);
        }
        let q = expr::divide(self.total()?, Decimal::from(self.count))
            .map_err(|e| format!("avg(): {e}"))?;
        decimal(&q.to_string(), true).map_err(|e| format!("avg(): {e}"))
    }
}

/// The decimal a float stands for, in units of 10^-10: the number of units
/// whose quotient is this float again.
fn scaled(f: f64) -> Option<i128> {
    let mut power = 1f64;
    for places in 0..=SMALL_PLACES {
        let n = (f * power).round();
        if n.abs() >= 9_007_199_254_740_992.0 {
            return None;
        }
        if n / power == f && n.abs() < 1e15 {
            return Some(n as i128 * 10i128.pow(SMALL_PLACES - places));
        }
        power *= 10.0;
    }
    None
}

#[derive(Clone, Copy)]
struct Total {
    average: bool,
}

impl Aggregate<Sum, Sql> for Total {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<Sum> {
        Ok(Sum::default())
    }

    fn step(&self, ctx: &mut Context<'_>, acc: &mut Sum) -> rusqlite::Result<()> {
        acc.add(ctx.get_raw(0), 1).map_err(failed)
    }

    fn finalize(&self, _: &mut Context<'_>, acc: Option<Sum>) -> rusqlite::Result<Sql> {
        self.result(acc.as_ref())
    }
}

impl WindowAggregate<Sum, Sql> for Total {
    fn value(&self, acc: Option<&mut Sum>) -> rusqlite::Result<Sql> {
        self.result(acc.as_deref())
    }

    fn inverse(&self, ctx: &mut Context<'_>, acc: &mut Sum) -> rusqlite::Result<()> {
        acc.add(ctx.get_raw(0), -1).map_err(failed)
    }
}

impl Total {
    fn result(&self, acc: Option<&Sum>) -> rusqlite::Result<Sql> {
        match acc {
            None => Ok(Sql::Null),
            Some(s) if self.average => s.average().map_err(failed),
            Some(s) => s.sum().map_err(failed),
        }
    }
}

/// The value of a subquery used as a value: SQLite would take the first of
/// several rows without a word.
struct OnlyRow;

impl Aggregate<(Sql, u32), Sql> for OnlyRow {
    fn init(&self, _: &mut Context<'_>) -> rusqlite::Result<(Sql, u32)> {
        Ok((Sql::Null, 0))
    }

    fn step(&self, ctx: &mut Context<'_>, acc: &mut (Sql, u32)) -> rusqlite::Result<()> {
        acc.1 += 1;
        if acc.1 > 1 {
            return Err(failed(
                "a subquery used as a value gives more than one row; use max(), min() or LIMIT 1 \
                 with ORDER BY to say which",
            ));
        }
        acc.0 = ctx
            .get_raw(0)
            .try_into()
            .map_err(|_| failed("text that is not UTF-8"))?;
        Ok(())
    }

    fn finalize(&self, _: &mut Context<'_>, acc: Option<(Sql, u32)>) -> rusqlite::Result<Sql> {
        Ok(acc.map_or(Sql::Null, |a| a.0))
    }
}

/// Registers what [`super::compile`] writes into the query.
pub(super) fn register(
    conn: &Connection,
    calcs: Vec<Calc>,
    conversions: Vec<Conversion>,
    places: &Places,
) -> rusqlite::Result<()> {
    // Not marked deterministic: `random()` and `now()` are not.
    let plain = FunctionFlags::SQLITE_UTF8;
    let fixed = plain | FunctionFlags::SQLITE_DETERMINISTIC;
    let calcs: Vec<(Calc, bool)> = calcs
        .into_iter()
        .map(|c| {
            let rounded = cut(&c.expr);
            (c, rounded)
        })
        .collect();
    let seen = places.clone();
    conn.create_scalar_function("hop_calc", -1, plain, move |ctx| {
        let (c, rounded) = &calcs[ctx.get::<i64>(0)? as usize];
        let at = |e: String| failed(format!("{}: {}", c.label, name_columns(e, &c.names)));
        let args = c
            .args
            .iter()
            .enumerate()
            .map(|(i, ty)| from_sql(ctx.get_raw(i + 1), *ty, &seen))
            .collect::<Result<Vec<_>, _>>()
            .map_err(at)?;
        let v = c.expr.value(&args).map_err(at)?.into_owned();
        to_sql(v, c.ty, *rounded).map_err(at)
    })?;
    let seen = places.clone();
    conn.create_scalar_function("hop_cast", 2, fixed, move |ctx| {
        let c = &conversions[ctx.get::<i64>(0)? as usize];
        let v = from_sql(ctx.get_raw(1), c.from, &seen)
            .and_then(|v| cast(&v, c.to))
            .and_then(|v| to_sql(v, c.to, false));
        match v {
            Err(_) if c.lenient => Ok(Sql::Null),
            v => v.map_err(|e| failed(format!("{}: {e}", c.label))),
        }
    })?;
    conn.create_scalar_function("hop_dec", 1, fixed, |ctx| {
        decimal(&ctx.get::<String>(0)?, false).map_err(failed)
    })?;
    let seen = places.clone();
    conn.create_scalar_function("hop_text", 2, plain, move |ctx| {
        let scale: i64 = ctx.get(1)?;
        Ok(match (ctx.get_raw(0), scale) {
            (ValueRef::Null, _) => None,
            (ValueRef::Integer(i), BOOLEAN) => Some((i != 0).to_string()),
            (v, FLOAT) => Some(
                from_sql(v, DataType::Float, &seen)
                    .map_err(failed)?
                    .to_string(),
            ),
            (v, scale) => {
                let ty = DataType::Decimal {
                    precision: 38,
                    scale: scale.clamp(0, 38) as u8,
                };
                Some(from_sql(v, ty, &seen).map_err(failed)?.to_string())
            }
        })
    })?;
    conn.create_window_function("hop_sum", 1, fixed, Total { average: false })?;
    conn.create_window_function("hop_avg", 1, fixed, Total { average: true })?;
    conn.create_aggregate_function("hop_one", 1, fixed, OnlyRow)
}

/// Second argument of `hop_text` for a value that is not a decimal.
pub(super) const BOOLEAN: i64 = -1;
pub(super) const FLOAT: i64 = -2;
