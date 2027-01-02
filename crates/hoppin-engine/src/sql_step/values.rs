//! Values between Hoppin and SQLite, and the functions the query calls.
//!
//! SQLite has no exact decimals, only binary floats. Decimals are therefore
//! kept as blobs whose bytes sort as the numbers do (see [`encode`]), so
//! SQLite compares, sorts, groups and joins them exactly. It never calculates
//! with them: every calculation goes through [`crate::expr`] or the exact
//! sums below.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hoppin_core::data::{DataType, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use num_bigint::BigInt;
use rusqlite::Connection;
use rusqlite::functions::{Aggregate, Context, FunctionFlags, WindowAggregate};
use rusqlite::types::{Value as Sql, ValueRef};
use rust_decimal::Decimal;

use crate::expr::{self, Arith, Expr, Num};
use crate::transform::cast;
use crate::wide::{self, Wide};

/// First byte of a negative number, of zero and of a positive one.
const NEGATIVE: u8 = 0x40;
const ZERO: u8 = 0x80;
const POSITIVE: u8 = 0xc0;

fn failed(e: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::UserFunctionError(e.into().into())
}

/// A plain decimal (`-12.50`) as bytes that sort as the number does: the
/// sign, the power of ten of the first digit, the digits without zeros at
/// either end, and an end mark. Negative numbers have every byte after the
/// sign inverted. Equal numbers give equal bytes.
pub(super) fn encode(d: &str) -> Result<Vec<u8>, String> {
    let wrong = || format!("`{d}` is not a number");
    let (negative, plain) = match d.strip_prefix('-') {
        Some(p) => (true, p),
        None => (false, d.strip_prefix('+').unwrap_or(d)),
    };
    let (int, frac) = plain.split_once('.').unwrap_or((plain, ""));
    let all = || int.bytes().chain(frac.bytes());
    if (int.is_empty() && frac.is_empty()) || !all().all(|b| b.is_ascii_digit()) {
        return Err(wrong());
    }
    let zeros = all().take_while(|&b| b == b'0').count();
    let mut digits: Vec<u8> = all().skip(zeros).map(|b| b - b'0' + 1).collect();
    while digits.last() == Some(&1) {
        digits.pop();
    }
    if digits.is_empty() {
        return Ok(vec![ZERO]);
    }
    let power = int.len() as i64 - zeros as i64;
    let power = u8::try_from(power + 128)
        .map_err(|_| format!("`{d}` is too large or too small for the sql step"))?;
    let mut out = Vec::with_capacity(digits.len() + 3);
    out.push(if negative { NEGATIVE } else { POSITIVE });
    out.push(power);
    out.append(&mut digits);
    out.push(0);
    if negative {
        out[1..].iter_mut().for_each(|b| *b = !*b);
    }
    Ok(out)
}

/// What [`encode`] wrote: sign, power of ten of the first digit, digits 0-9.
fn parts(b: &[u8]) -> Result<(bool, i64, Vec<u8>), String> {
    let wrong = || "a value that is not a number was read as one".to_string();
    let negative = match b.first() {
        Some(&ZERO) => return Ok((false, 0, Vec::new())),
        Some(&NEGATIVE) => true,
        Some(&POSITIVE) => false,
        _ => return Err(wrong()),
    };
    let plain = |x: u8| if negative { !x } else { x };
    let [_, power, digits @ .., _] = b else {
        return Err(wrong());
    };
    let digits = digits
        .iter()
        .map(|&d| plain(d).checked_sub(1).filter(|d| *d < 10))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(wrong)?;
    Ok((negative, i64::from(plain(*power)) - 128, digits))
}

/// The plain decimal that [`encode`] wrote.
pub(super) fn decode(b: &[u8]) -> Result<String, String> {
    let (negative, power, digits) = parts(b)?;
    if digits.is_empty() {
        return Ok("0".into());
    }
    let mut out = String::with_capacity(digits.len() + 8);
    if negative {
        out.push('-');
    }
    let text = |d: &u8| char::from(b'0' + d);
    if power <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-power) as usize));
        out.extend(digits.iter().map(text));
    } else {
        let power = power as usize;
        out.extend(digits.iter().take(power).map(text));
        out.extend(std::iter::repeat_n('0', power.saturating_sub(digits.len())));
        if digits.len() > power {
            out.push('.');
            out.extend(digits[power..].iter().map(text));
        }
    }
    Ok(out)
}

fn blob(d: &str) -> Result<Sql, String> {
    Ok(Sql::Blob(encode(d)?))
}

/// A value of a column of type `ty` as SQLite keeps it.
pub(super) fn to_sql(v: Value, ty: DataType) -> Result<Sql, String> {
    let v = expr::conform_into(v, ty);
    Ok(match (v, ty) {
        (Value::Null, _) => Sql::Null,
        (Value::Bool(b), DataType::Boolean) => Sql::Integer(b.into()),
        (Value::Int(i), DataType::Integer) => Sql::Integer(i),
        (Value::Decimal(d), DataType::Decimal { .. }) => blob(&d)?,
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
/// The error [`to_sql`] would give for a value already of type `ty`.
pub(super) fn check(v: &Value, ty: DataType) -> Result<(), String> {
    match (v, ty) {
        (Value::Null, _)
        | (Value::Bool(_), DataType::Boolean)
        | (Value::Int(_), DataType::Integer)
        | (Value::Text(_), DataType::String)
        | (Value::Date(_), DataType::Date)
        | (Value::Timestamp(_), DataType::Timestamp) => Ok(()),
        _ => to_sql(v.clone(), ty).map(|_| ()),
    }
}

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
        (ValueRef::Blob(b), DataType::Decimal { scale, .. }) => {
            Value::Decimal(padded(decode(b)?, places.of(scale)))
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

/// An exact sum. SQLite's own adds floats.
#[derive(Default)]
pub(super) struct Sum {
    /// In units of 10^-10.
    small: i128,
    /// What has more places or digits than `small` takes, in units of 10^-38.
    rest: BigInt,
    /// Values that were decimals.
    decimals: i64,
    count: i64,
}

const SMALL_PLACES: u32 = 10;

/// `small + units` where it fits, else `units` alone and `small` to be kept
/// elsewhere.
fn carry(small: i128, units: i128) -> (i128, Option<i128>) {
    match small.checked_add(units) {
        Some(sum) => (sum, None),
        None => (units, Some(small)),
    }
}

fn too_long() -> String {
    "the sum has more digits than can be kept (38 at most)".into()
}

/// `w` in units of 10^-38.
fn units(w: Wide) -> BigInt {
    let (mantissa, scale) = w.parts();
    BigInt::from(mantissa) * BigInt::from(10u32).pow(wide::DIGITS - scale)
}

impl Sum {
    /// Adds `units` of 10^-10, moving what does not fit to `rest`.
    fn add_small(&mut self, units: i128) {
        let (small, moved) = carry(self.small, units);
        self.small = small;
        if let Some(moved) = moved {
            let ten = BigInt::from(10u32).pow(wide::DIGITS - SMALL_PLACES);
            self.rest += BigInt::from(moved) * ten;
        }
    }

    pub(super) fn add(&mut self, v: ValueRef<'_>, sign: i64) -> Result<(), String> {
        match v {
            ValueRef::Null => return Ok(()),
            ValueRef::Integer(i) => {
                self.add_small(i128::from(i) * 10i128.pow(SMALL_PLACES) * i128::from(sign));
            }
            ValueRef::Blob(b) => {
                self.decimals += sign;
                match scaled(b)? {
                    Some(n) => self.add_small(n * i128::from(sign)),
                    None => {
                        let d = Wide::parse(&decode(b)?).ok_or_else(too_long)?;
                        self.rest += units(d) * sign;
                    }
                }
            }
            _ => return Err("only numbers can be added".into()),
        }
        self.count += sign;
        Ok(())
    }

    /// Without zeros at the end.
    fn total(&self) -> Result<Wide, String> {
        let ten = BigInt::from(10u32);
        let mut n = BigInt::from(self.small) * ten.pow(wide::DIGITS - SMALL_PLACES) + &self.rest;
        let mut places = wide::DIGITS;
        while places > 0 && &n % 10u32 == BigInt::ZERO {
            n /= 10u32;
            places -= 1;
        }
        let n = i128::try_from(n).map_err(|_| too_long())?;
        Wide::new(n, places).ok_or_else(too_long)
    }

    pub(super) fn sum(&self) -> Result<Sql, String> {
        if self.count == 0 {
            return Ok(Sql::Null);
        }
        let d = self.total()?.to_string();
        if self.decimals == 0 {
            return d
                .parse()
                .map(Sql::Integer)
                .map_err(|_| format!("sum(): {d} is too large for a whole number (64 bits)"));
        }
        blob(&d).map_err(|e| format!("sum(): {e}"))
    }

    pub(super) fn average(&self) -> Result<Sql, String> {
        if self.count == 0 {
            return Ok(Sql::Null);
        }
        let total = self.total()?;
        let total = Decimal::from_str_exact(&total.to_string())
            .map(Num::Dec)
            .unwrap_or(Num::Wide(total));
        let q = expr::exact(total, Arith::Div, Num::Int(self.count))
            .map_err(|e| format!("avg(): {e}"))?;
        let Value::Decimal(q) = q else {
            return Err("avg(): not a number".into());
        };
        blob(&q).map_err(|e| format!("avg(): {e}"))
    }
}

/// An encoded decimal in units of 10^-10, if it has few enough digits.
fn scaled(b: &[u8]) -> Result<Option<i128>, String> {
    let (negative, power, digits) = parts(b)?;
    let zeros = power - digits.len() as i64 + i64::from(SMALL_PLACES);
    if digits.len() > 18 || !(0..=18).contains(&zeros) {
        return Ok((digits.is_empty()).then_some(0));
    }
    let n = digits.iter().fold(0i128, |n, &d| n * 10 + i128::from(d)) * 10i128.pow(zeros as u32);
    Ok(Some(if negative { -n } else { n }))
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
    let seen = places.clone();
    conn.create_scalar_function("hop_calc", -1, plain, move |ctx| {
        let c = &calcs[ctx.get::<i64>(0)? as usize];
        let at = |e: String| failed(format!("{}: {}", c.label, name_columns(e, &c.names)));
        let args = c
            .args
            .iter()
            .enumerate()
            .map(|(i, ty)| from_sql(ctx.get_raw(i + 1), *ty, &seen))
            .collect::<Result<Vec<_>, _>>()
            .map_err(at)?;
        let v = c.expr.value(&args).map_err(at)?.into_owned();
        to_sql(v, c.ty).map_err(at)
    })?;
    let seen = places.clone();
    conn.create_scalar_function("hop_cast", 2, fixed, move |ctx| {
        let c = &conversions[ctx.get::<i64>(0)? as usize];
        let v = from_sql(ctx.get_raw(1), c.from, &seen)
            .and_then(|v| cast(&v, c.to))
            .and_then(|v| to_sql(v, c.to));
        match v {
            Err(_) if c.lenient => Ok(Sql::Null),
            v => v.map_err(|e| failed(format!("{}: {e}", c.label))),
        }
    })?;
    conn.create_scalar_function("hop_dec", 1, fixed, |ctx| {
        blob(&ctx.get::<String>(0)?).map_err(failed)
    })?;
    // Whole numbers (and true and false) next to decimals.
    conn.create_scalar_function("hop_dec_of", 1, fixed, |ctx| match ctx.get_raw(0) {
        ValueRef::Integer(i) => blob(&i.to_string()).map_err(failed),
        v => v.try_into().map_err(|_| failed("text that is not UTF-8")),
    })?;
    // Decimals next to floats.
    conn.create_scalar_function("hop_float", 1, fixed, |ctx| match ctx.get_raw(0) {
        ValueRef::Blob(b) => decode(b)
            .and_then(|d| d.parse().map_err(|_| format!("`{d}` is not a number")))
            .map(Sql::Real)
            .map_err(failed),
        ValueRef::Integer(i) => Ok(Sql::Real(i as f64)),
        v => v.try_into().map_err(|_| failed("text that is not UTF-8")),
    })?;
    let seen = places.clone();
    conn.create_scalar_function("hop_text", 2, plain, move |ctx| {
        as_text(ctx.get_raw(0), ctx.get(1)?, &seen).map_err(failed)
    })?;
    conn.create_window_function("hop_sum", 1, fixed, Total { average: false })?;
    conn.create_window_function("hop_avg", 1, fixed, Total { average: true })?;
    conn.create_aggregate_function("hop_one", 1, fixed, OnlyRow)
}

/// `hop_text`: a value as text, `scale` saying what it is.
pub(super) fn as_text(
    v: ValueRef<'_>,
    scale: i64,
    places: &Places,
) -> Result<Option<String>, String> {
    Ok(match (v, scale) {
        (ValueRef::Null, _) => None,
        (ValueRef::Integer(i), BOOLEAN) => Some((i != 0).to_string()),
        (v, FLOAT) => Some(from_sql(v, DataType::Float, places)?.to_string()),
        (v, scale) => {
            let ty = DataType::Decimal {
                precision: 38,
                scale: scale.clamp(0, 38) as u8,
            };
            Some(from_sql(v, ty, places)?.to_string())
        }
    })
}

/// Second argument of `hop_text` for a value that is not a decimal.
pub(super) const BOOLEAN: i64 = -1;
pub(super) const FLOAT: i64 = -2;

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    /// The bytes sort as the numbers do, and read back the same.
    #[test]
    fn blobs_sort_as_numbers() {
        let ascending = [
            "-100",
            "-99.5",
            "-12.3401",
            "-12.34",
            "-1",
            "-0.2",
            "-0.19",
            "-0.0001",
            "0",
            "0.0001",
            "0.19",
            "0.2",
            "1",
            "1.2",
            "1.23",
            "12",
            "99.5",
            "100",
            "99999999999999999999999999999999999999",
        ];
        let blobs: Vec<Vec<u8>> = ascending.iter().map(|d| encode(d).unwrap()).collect();
        assert!(blobs.windows(2).all(|w| w[0] < w[1]), "{blobs:?}");
        for (d, b) in ascending.iter().zip(&blobs) {
            assert_eq!(decode(b).unwrap(), *d);
        }
        assert_eq!(encode("-0.00").unwrap(), encode("0").unwrap());
        assert_eq!(encode("012.50").unwrap(), encode("12.5").unwrap());
        assert!(encode("1e5").is_err() && encode("").is_err());
    }
}

#[cfg(kani)]
#[path = "../../tests/kani/sql_sum.rs"]
mod proofs;
