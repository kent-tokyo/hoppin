//! Checkpoints for incremental loads (`db-input` with `incremental`).
//!
//! A `db-input` step with `incremental = "更新日時"` reads only the rows after
//! the last row of the last successful run. The last row is kept in a state
//! file next to the definition (`売上.hoppin.toml` →
//! `売上.hoppin.state.json`) and is saved only after every output has
//! committed, so a failed run reads the same rows again.
//!
//! "After" is decided by the column and, when there is one, a key that tells
//! rows with the same value apart (`incremental-key`, by default the primary
//! key of a `table` input): `updated_at > :t OR (updated_at = :t AND id >
//! :id)`. Without a key, rows that get the same value as the last row after
//! the run would be missed, so a key matters for timestamps.
//!
//! `lookback` reads a window before the last value again on every run (for
//! rows written late, with an older timestamp); the output must then be an
//! upsert so the rows read twice are not added twice.
//!
//! Rows with no value (NULL) in the column are read by the first run only,
//! unless `incremental-nulls = "every-run"`.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hoppin_core::data::Value;
use hoppin_core::date::{Date, Timestamp, parse_date, parse_timestamp};
use hoppin_core::period::{date_of_days, days_from_civil};
use rust_decimal::Decimal;
use serde_json::{Map, Value as Json, json};

/// The state file of a definition file.
pub fn state_file(definition: &Path) -> PathBuf {
    let name = definition
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = name.strip_suffix(".toml").unwrap_or(&name);
    definition.with_file_name(format!("{stem}.state.json"))
}

/// What a saved value is, for writing it back into SQL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    /// Written unquoted.
    Number,
    #[default]
    Text,
    /// ISO `2026-12-17`.
    Date,
    /// ISO `2026-12-17 12:00:00[.fraction]`.
    Timestamp,
    /// A timestamp with its offset, `2026-12-17 12:00:00+09:00`, from a
    /// column the input said is zoned ([`Point::zoned_columns`]).
    Zoned,
}

/// The offset at the end of a zoned value (`+09:00`), and what is before it.
fn split_offset(v: &str) -> (&str, Option<&str>) {
    match v.len().checked_sub(6).and_then(|i| v.split_at_checked(i)) {
        Some((time, offset)) if offset.starts_with(['+', '-']) && offset.as_bytes()[3] == b':' => {
            (time, Some(offset))
        }
        _ => (v, None),
    }
}

/// The moment a zoned value names, as UTC seconds and nanoseconds; a value
/// without an offset (saved by an earlier version) is UTC.
fn instant(v: &str) -> Option<(i64, u32)> {
    let (time, offset) = split_offset(v);
    let t = parse_timestamp(time)?;
    let east = match offset {
        Some(o) => {
            let h: i64 = o.get(1..3)?.parse().ok()?;
            let m: i64 = o.get(4..6)?.parse().ok()?;
            let secs = h * 3600 + m * 60;
            if o.starts_with('-') { -secs } else { secs }
        }
        None => 0,
    };
    let day = days_from_civil(t.date.year, t.date.month, t.date.day);
    let local =
        day * 86_400 + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second);
    Some((local - east, t.nanos))
}

impl Kind {
    fn of(v: &Value) -> Kind {
        match v {
            Value::Int(_) | Value::Decimal(_) | Value::Float(_) => Kind::Number,
            Value::Date(_) => Kind::Date,
            Value::Timestamp(_) => Kind::Timestamp,
            _ => Kind::Text,
        }
    }

    fn name(self) -> Option<&'static str> {
        match self {
            Kind::Date => Some("date"),
            Kind::Timestamp => Some("timestamp"),
            Kind::Zoned => Some("timestamptz"),
            _ => None,
        }
    }

    fn read(m: &Json) -> Kind {
        match m.get("type").and_then(Json::as_str) {
            Some("date") => Kind::Date,
            Some("timestamp") => Kind::Timestamp,
            Some("timestamptz") => Kind::Zoned,
            _ if m.get("numeric").and_then(Json::as_bool) == Some(true) => Kind::Number,
            _ => Kind::Text,
        }
    }

    fn write(self, o: &mut Json) {
        o["numeric"] = json!(self == Kind::Number);
        if let Some(n) = self.name() {
            o["type"] = json!(n);
        }
    }
}

/// One saved value: as text (ISO for dates and timestamps), `None` for NULL.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    pub column: String,
    pub value: Option<String>,
    pub kind: Kind,
}

impl Saved {
    fn of(column: &str, v: &Value) -> Saved {
        Saved {
            column: column.to_string(),
            value: (!matches!(v, Value::Null)).then(|| v.to_string()),
            kind: Kind::of(v),
        }
    }

    fn sql(&self, lit: &impl Fn(&str, Kind) -> String) -> Option<String> {
        let v = self.value.as_deref()?;
        Some(if self.kind == Kind::Number {
            v.to_string()
        } else {
            lit(v, self.kind)
        })
    }
}

/// The last row of a successful run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Mark {
    pub column: String,
    /// The value as text (ISO for dates and timestamps).
    pub value: String,
    pub kind: Kind,
    /// The key of the last row among those with `value` (empty: no key).
    pub key: Vec<Saved>,
}

impl std::fmt::Display for Mark {
    /// `更新日時 = 2026-12-17 12:00:00 (id = 42)`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} = {}", self.column, self.value)?;
        if !self.key.is_empty() {
            let key: Vec<String> = self
                .key
                .iter()
                .map(|k| format!("{} = {}", k.column, k.value.as_deref().unwrap_or("NULL")))
                .collect();
            write!(f, " ({})", key.join(", "))?;
        }
        Ok(())
    }
}

impl Mark {
    /// For `--json`: `{"column", "value", "key": {column: value}}`.
    pub fn to_json(&self) -> Json {
        let mut o = json!({"column": self.column, "value": self.value});
        if !self.key.is_empty() {
            o["key"] = self
                .key
                .iter()
                .map(|k| (k.column.clone(), json!(k.value)))
                .collect::<Map<_, _>>()
                .into();
        }
        o
    }
}

/// `lookback`: how far before the last value to read again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookback {
    /// For number columns.
    Number(Decimal),
    /// For date and timestamp columns.
    Seconds(i64),
}

impl Lookback {
    /// `"30m"`, `"2h"`, `"3d"`, `"90s"` or a number (`"1000"`).
    pub fn parse(s: &str) -> Result<Lookback, String> {
        let t = s.trim();
        let bad = || {
            format!(
                "`lookback = \"{s}\"` is not a time or a number; write a time such as \
                 \"30m\", \"2h\" or \"3d\" (s, m, h, d) for a timestamp or date column, \
                 or a number such as \"1000\" for a number column"
            )
        };
        if let Ok(n) = t.parse::<Decimal>() {
            return if n.is_sign_negative() {
                Err(bad())
            } else {
                Ok(Lookback::Number(n))
            };
        }
        let unit = match t.chars().last() {
            Some('s') => 1,
            Some('m') => 60,
            Some('h') => 3600,
            Some('d') => 86_400,
            _ => return Err(bad()),
        };
        let n: i64 = t[..t.len() - 1].trim().parse().map_err(|_| bad())?;
        if n < 0 {
            return Err(bad());
        }
        Ok(Lookback::Seconds(n.checked_mul(unit).ok_or_else(bad)?))
    }

    /// The value `self` before `mark`.
    fn before(&self, mark: &str, kind: Kind) -> Result<(String, Kind), String> {
        match self {
            Lookback::Number(n) => {
                let v: Decimal = mark
                    .parse()
                    .ok()
                    .filter(|_| kind == Kind::Number)
                    .ok_or_else(|| {
                        format!(
                            "`lookback` is a number but the last value `{mark}` is not; \
                             for a timestamp or date column write a time such as \"30m\" or \"2d\""
                        )
                    })?;
                Ok((
                    v.checked_sub(*n)
                        .ok_or("lookback value out of range")?
                        .normalize()
                        .to_string(),
                    Kind::Number,
                ))
            }
            Lookback::Seconds(secs) => {
                if kind == Kind::Zoned
                    && let (time, Some(offset)) = split_offset(mark)
                {
                    let (from, _) = self.before(time, Kind::Timestamp)?;
                    return Ok((format!("{from}{offset}"), Kind::Zoned));
                }
                if let Some(t) = parse_timestamp(mark) {
                    let day = days_from_civil(t.date.year, t.date.month, t.date.day);
                    let total = (day * 86_400
                        + i64::from(t.hour) * 3600
                        + i64::from(t.minute) * 60
                        + i64::from(t.second))
                    .checked_sub(*secs)
                    .ok_or("lookback date out of range")?;
                    let day = total.div_euclid(86_400);
                    if day < days_from_civil(1, 1, 1) {
                        return Err("lookback date out of range".into());
                    }
                    let (y, m, d) = date_of_days(day);
                    let rest = total.rem_euclid(86_400);
                    let t = Timestamp {
                        date: Date::new(y, m, d).ok_or("date out of range")?,
                        hour: (rest / 3600) as u8,
                        minute: (rest % 3600 / 60) as u8,
                        second: (rest % 60) as u8,
                        nanos: t.nanos,
                    };
                    return Ok((t.to_string(), Kind::Timestamp));
                }
                if let Some(d) = parse_date(mark) {
                    // Whole days, rounded up so the window is never shorter.
                    let days = secs / 86_400 + i64::from(secs % 86_400 != 0);
                    let day = days_from_civil(d.year, d.month, d.day)
                        .checked_sub(days)
                        .ok_or("lookback date out of range")?;
                    if day < days_from_civil(1, 1, 1) {
                        return Err("lookback date out of range".into());
                    }
                    let (y, m, d) = date_of_days(day);
                    let d = Date::new(y, m, d).ok_or("date out of range")?;
                    return Ok((d.to_string(), Kind::Date));
                }
                Err(format!(
                    "`lookback` is a time but the last value `{mark}` is not a date or \
                     timestamp; for a number column write a number such as \"1000\""
                ))
            }
        }
    }
}

/// How an incremental input reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub column: String,
    /// Columns that tell rows with the same `column` value apart (empty: the
    /// primary key of a `table` input, if it has one).
    pub key: Vec<String>,
    pub lookback: Option<Lookback>,
    /// Read rows with NULL in `column` on every run (else the first only).
    pub nulls_every_run: bool,
}

#[derive(Debug, Default)]
struct State {
    /// The key columns in use (set when the input opens).
    key: Vec<String>,
    /// The last row so far: column value and key values.
    max: Option<(Value, Vec<Value>)>,
    /// More than one row has the value and key of `max`.
    shared: bool,
    /// Text compares by UTF-16 code units (the database's binary order),
    /// not by code points.
    utf16: bool,
    /// Columns of a timestamp type that carries a time zone.
    zoned: Vec<String>,
    /// Date-time columns whose stored text may differ from how Hoppin
    /// writes the value (SQLite).
    free_form: Vec<String>,
}

impl State {
    fn is_zoned(&self, column: &str) -> bool {
        self.zoned.iter().any(|z| z.eq_ignore_ascii_case(column))
    }
}

/// One incremental input in a run.
#[derive(Debug, Clone)]
pub struct Point {
    pub step: String,
    pub settings: Settings,
    /// From the last successful run (`None`: read everything).
    pub since: Option<Mark>,
    state: Arc<Mutex<State>>,
}

impl Point {
    pub fn new(step: &str, settings: Settings, since: Option<Mark>) -> Point {
        let state = State {
            key: settings.key.clone(),
            max: None,
            shared: false,
            utf16: false,
            zoned: Vec::new(),
            free_form: Vec::new(),
        };
        Point {
            step: step.to_string(),
            settings,
            since,
            state: Arc::new(Mutex::new(state)),
        }
    }

    pub fn column(&self) -> &str {
        &self.settings.column
    }

    /// The key columns in use.
    pub fn key(&self) -> Vec<String> {
        self.state.lock().expect("not poisoned").key.clone()
    }

    /// Uses `key` (the table's primary key) when no key was given.
    pub fn default_key(&self, key: Vec<String>) {
        let mut st = self.state.lock().expect("not poisoned");
        if st.key.is_empty() {
            st.key = key;
        }
    }

    /// Why rows can be missed: no key tells rows with the same value
    /// apart and no `lookback` reads them again (`None`: nothing to say).
    /// `table`: the table read (`None` for a query).
    pub fn no_key_warning(&self, table: Option<&str>) -> Option<String> {
        if !self.key().is_empty() || self.settings.lookback.is_some() {
            return None;
        }
        let c = &self.settings.column;
        let why = match table {
            Some(t) => format!("table `{t}` has no primary key Hoppin could read"),
            None => "a query has no primary key".to_string(),
        };
        Some(format!(
            "step `{}`: {why}, so rows are told apart by `{c}` alone; a row added later with the same `{c}` as the last row read is missed. \
             Name the key (incremental-key = \"id\") or read the last stretch again (lookback = \"10m\", with an upsert output)",
            self.step
        ))
    }

    /// Text values compare by UTF-16 code units, as the database's binary
    /// order does (SQL Server).
    pub fn utf16_text(&self) {
        self.state.lock().expect("not poisoned").utf16 = true;
    }

    /// These date-time columns are stored as text in any of the usual forms
    /// (SQLite), so the condition reads them as Hoppin does.
    pub fn free_form_times(&self, columns: Vec<String>) {
        self.state.lock().expect("not poisoned").free_form = columns;
    }

    /// These columns are timestamps with a time zone: their values compare
    /// by the moment they name, not as text.
    pub fn zoned_columns(&self, columns: Vec<String>) {
        self.state.lock().expect("not poisoned").zoned = columns;
    }

    /// The saved mark with the kinds of the zoned columns set, also in one
    /// saved by a version that read them as UTC text without an offset.
    fn zoned_mark(&self) -> Option<Mark> {
        let mut m = self.since.clone()?;
        let st = self.state.lock().expect("not poisoned");
        let fix = |column: &str, kind: &mut Kind, value: Option<&mut String>| {
            if st.is_zoned(column) {
                *kind = Kind::Zoned;
                if let Some(v) = value
                    && split_offset(v).1.is_none()
                {
                    v.push_str("+00:00");
                }
            }
        };
        fix(&m.column, &mut m.kind, Some(&mut m.value));
        for k in &mut m.key {
            fix(&k.column, &mut k.kind, k.value.as_mut());
        }
        Some(m)
    }

    /// `WHERE` condition for the rows to read (`None`: all rows); `ident`
    /// quotes a column, `lit` writes a text, date or timestamp literal, and
    /// `text` wraps both sides of a text comparison so that the database
    /// compares in binary order, as Hoppin does when it picks the last row
    /// (its collation may ignore letter case, width or accents).
    pub fn condition(
        &self,
        ident: impl Fn(&str) -> String,
        lit: impl Fn(&str, Kind) -> String,
        text: impl Fn(&str) -> String,
    ) -> Result<Option<String>, String> {
        let Some(m) = self.zoned_mark() else {
            return Ok(None);
        };
        let free = self.state.lock().expect("not poisoned").free_form.clone();
        let is_free = |c: &str| free.iter().any(|f| f.eq_ignore_ascii_case(c));
        let raw = ident(&m.column);
        let ident = |c: &str| {
            if is_free(c) {
                as_displayed(&ident(c))
            } else {
                ident(c)
            }
        };
        // Keeps an index on the column in use: every way of writing a time
        // starts with its date.
        let from_day = |cond: String, from: &str, kind: Kind| match from.get(..10) {
            Some(day) if is_free(&m.column) => {
                format!("({raw} >= {} AND {cond})", lit(day, kind))
            }
            _ => cond,
        };
        let c = ident(&m.column);
        let value = |v: &str, kind: Kind| {
            if kind == Kind::Number {
                v.to_string()
            } else {
                lit(v, kind)
            }
        };
        let cmp_col = if m.kind == Kind::Text {
            text(&c)
        } else {
            c.clone()
        };
        let cond = if let Some(lb) = &self.settings.lookback {
            let (from, kind) = lb.before(&m.value, m.kind)?;
            from_day(format!("{c} >= {}", value(&from, kind)), &from, kind)
        } else {
            let v = value(&m.value, m.kind);
            let v = if m.kind == Kind::Text { text(&v) } else { v };
            let c = &cmp_col;
            let key = self.key();
            let same_key = !key.is_empty()
                && m.key.len() == key.len()
                && m.key.iter().zip(&key).all(|(s, k)| s.column == *k);
            let cond = match same_key
                .then(|| after_key(&m.key, &ident, &lit, &text))
                .flatten()
            {
                Some(k) => format!("({c} > {v} OR ({c} = {v} AND {k}))"),
                None => format!("{c} > {v}"),
            };
            from_day(cond, &m.value, m.kind)
        };
        Ok(Some(if self.settings.nulls_every_run {
            format!("({cond} OR {c} IS NULL)")
        } else {
            cond
        }))
    }

    /// Takes a row into account: its value in the column and its key
    /// values (in [`Point::key`] order).
    pub fn see(&self, v: &Value, key: Vec<Value>) {
        if matches!(v, Value::Null) {
            return;
        }
        let mut st = self.state.lock().expect("not poisoned");
        let utf16 = st.utf16;
        let zoned = st.is_zoned(&self.settings.column);
        let zoned_key: Vec<bool> = st.key.iter().map(|k| st.is_zoned(k)).collect();
        let order = st.max.as_ref().map(|(mv, mk)| {
            compare_as(v, mv, zoned, utf16).then_with(|| compare_keys(&key, mk, &zoned_key, utf16))
        });
        match order {
            None | Some(Ordering::Greater) => {
                st.max = Some((v.clone(), key));
                st.shared = false;
            }
            Some(Ordering::Equal) if !key.is_empty() => st.shared = true,
            _ => {}
        }
    }

    /// Why rows can be missed although there is a key: the last row's value
    /// and key are not its own (`None`: they are, as far as this run saw).
    pub fn shared_key_warning(&self) -> Option<String> {
        let st = self.state.lock().expect("not poisoned");
        if !st.shared || self.settings.lookback.is_some() {
            return None;
        }
        Some(format!(
            "step `{}`: several rows have the same `{}` and {} as the last row read, so the key does not tell rows apart; \
             a row added later with those values is missed. Name a unique key (incremental-key) or read the last stretch again (lookback)",
            self.step,
            self.settings.column,
            st.key
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    /// The mark to save: this run's last row, or the old mark when no row
    /// was read (or, with `lookback`, when the old mark is later).
    pub fn next(&self) -> Option<Mark> {
        let st = self.state.lock().expect("not poisoned");
        let Some((v, key)) = &st.max else {
            return self.since.clone();
        };
        let saved = Saved::of(&self.settings.column, v);
        let zoned = st.is_zoned(&saved.column);
        let mark = Mark {
            column: saved.column,
            value: saved.value.unwrap_or_default(),
            kind: if zoned { Kind::Zoned } else { saved.kind },
            key: st
                .key
                .iter()
                .zip(key)
                .map(|(c, v)| {
                    let mut k = Saved::of(c, v);
                    if st.is_zoned(c) {
                        k.kind = Kind::Zoned;
                    }
                    k
                })
                .collect(),
        };
        if let Some(old) = &self.since
            && old.column == mark.column
            && compare_as(&as_value(old), &as_value(&mark), zoned, st.utf16) == Ordering::Greater
        {
            return Some(old.clone());
        }
        Some(mark)
    }
}

/// SQL for a SQLite date-time column as Hoppin reads it: SQLite keeps the text
/// as written (`T` or a space, with or without seconds, trailing zeros), and
/// compares it letter by letter.
fn as_displayed(column: &str) -> String {
    let t = format!("replace({column}, 'T', ' ')");
    format!(
        "(CASE WHEN length({t}) = 16 THEN {t} || ':00' \
         WHEN instr({t}, '.') > 0 THEN rtrim(rtrim({t}, '0'), '.') ELSE {t} END)"
    )
}

fn as_value(m: &Mark) -> Value {
    if m.kind == Kind::Number {
        Value::decimal(&m.value).unwrap_or_else(|| Value::Text(m.value.clone()))
    } else {
        Value::Text(m.value.clone())
    }
}

/// `k1 > a OR (k1 = a AND (k2 > b))`. A saved NULL comes before every value,
/// as in [`compare_keys`]. Text keys compare in binary order (`text`).
fn after_key(
    key: &[Saved],
    ident: &impl Fn(&str) -> String,
    lit: &impl Fn(&str, Kind) -> String,
    text: &impl Fn(&str) -> String,
) -> Option<String> {
    let (first, rest) = key.split_first()?;
    let mut k = ident(&first.column);
    let (later, same) = match first.sql(lit) {
        Some(mut v) => {
            if first.kind == Kind::Text {
                k = text(&k);
                v = text(&v);
            }
            (format!("{k} > {v}"), format!("{k} = {v}"))
        }
        None => (format!("{k} IS NOT NULL"), format!("{k} IS NULL")),
    };
    Some(match after_key(rest, ident, lit, text) {
        Some(rest) => format!("({later} OR ({same} AND {rest}))"),
        None => later,
    })
}

/// [`compare_in`], by the moment named for a zoned column.
fn compare_as(a: &Value, b: &Value, zoned: bool, utf16: bool) -> Ordering {
    if zoned && let (Some(x), Some(y)) = (instant(&a.to_string()), instant(&b.to_string())) {
        return x.cmp(&y);
    }
    compare_in(a, b, utf16)
}

fn compare_keys(a: &[Value], b: &[Value], zoned: &[bool], utf16: bool) -> Ordering {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let o = match (x, y) {
            (Value::Null, Value::Null) => Ordering::Equal,
            (Value::Null, _) => Ordering::Less,
            (_, Value::Null) => Ordering::Greater,
            _ => compare_as(x, y, zoned.get(i) == Some(&true), utf16),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

/// Order of two numbers when one of them is binary floating point. A decimal
/// keeps 28 digits of a float at most and rounds the last ones away, so
/// neighbouring floats would compare as equal.
fn float_order(a: &Value, b: &Value) -> Option<Ordering> {
    let float = |v: &Value| match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        Value::Decimal(s) => s.parse().ok(),
        _ => None,
    };
    if !matches!(a, Value::Float(_)) && !matches!(b, Value::Float(_)) {
        return None;
    }
    let (x, y) = (float(a)?, float(b)?);
    Some(x.partial_cmp(&y).unwrap_or_else(|| x.total_cmp(&y)))
}

fn number(v: &Value) -> Option<Decimal> {
    match v {
        Value::Int(i) => Some(Decimal::from(*i)),
        Value::Decimal(s) => s.parse().ok(),
        Value::Float(f) => Decimal::try_from(*f).ok(),
        _ => None,
    }
}

/// Compare plain decimal values exactly, including numbers beyond rust_decimal's range.
fn exact_decimal_order(a: &Value, b: &Value) -> Option<Ordering> {
    fn text(value: &Value) -> Option<String> {
        match value {
            Value::Int(n) => Some(n.to_string()),
            Value::Decimal(s) if Value::decimal(s).is_some() => Some(s.clone()),
            _ => None,
        }
    }
    fn parts(s: &str) -> (bool, &str, &str) {
        let negative = s.starts_with('-');
        let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let whole = whole.trim_start_matches('0');
        let fraction = fraction.trim_end_matches('0');
        (
            negative && (!whole.is_empty() || !fraction.is_empty()),
            whole,
            fraction,
        )
    }
    let a = text(a)?;
    let b = text(b)?;
    let (a_negative, a_whole, a_fraction) = parts(&a);
    let (b_negative, b_whole, b_fraction) = parts(&b);
    if a_negative != b_negative {
        return Some(if a_negative {
            Ordering::Less
        } else {
            Ordering::Greater
        });
    }
    let order = a_whole
        .len()
        .cmp(&b_whole.len())
        .then_with(|| a_whole.cmp(b_whole))
        .then_with(|| {
            a_fraction
                .bytes()
                .chain(std::iter::repeat(b'0'))
                .zip(b_fraction.bytes().chain(std::iter::repeat(b'0')))
                .take(a_fraction.len().max(b_fraction.len()))
                .find_map(|(a, b)| (a != b).then(|| a.cmp(&b)))
                .unwrap_or(Ordering::Equal)
        });
    Some(if a_negative { order.reverse() } else { order })
}

/// Order of two values of one column: numbers by value, everything else by
/// text (ISO dates and timestamps sort as text).
pub fn compare(a: &Value, b: &Value) -> Ordering {
    compare_in(a, b, false)
}

/// [`compare`], with text by UTF-16 code units when `utf16` (code points
/// otherwise, the binary order of UTF-8).
fn compare_in(a: &Value, b: &Value, utf16: bool) -> Ordering {
    if let Some(order) = exact_decimal_order(a, b).or_else(|| float_order(a, b)) {
        return order;
    }
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ if utf16 => a
            .to_string()
            .encode_utf16()
            .cmp(b.to_string().encode_utf16()),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

/// Reads the marks saved in `path` (none when the file does not exist).
pub fn load(path: &Path) -> Result<Vec<(String, Mark)>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let bad = |why: &str| {
        format!(
            "{} is not a valid Hoppin state file ({why}). Restore it from a backup, or \
             run with --full to read everything again (the broken file is kept as \
             .json.broken; use an upsert output so rows already loaded are not added twice)",
            path.display()
        )
    };
    let json: Json = serde_json::from_str(&text).map_err(|e| bad(&e.to_string()))?;
    let steps = json
        .get("checkpoints")
        .and_then(Json::as_object)
        .ok_or_else(|| bad("no `checkpoints`"))?;
    let saved = |m: &Json| -> Result<Saved, String> {
        Ok(Saved {
            column: m
                .get("column")
                .and_then(Json::as_str)
                .ok_or_else(|| bad("a key has no `column`"))?
                .to_string(),
            value: m.get("value").and_then(Json::as_str).map(str::to_string),
            kind: Kind::read(m),
        })
    };
    steps
        .iter()
        .map(|(step, m)| {
            let get = |k: &str| {
                m.get(k)
                    .and_then(Json::as_str)
                    .map(str::to_string)
                    .ok_or_else(|| bad(&format!("step `{step}` has no `{k}`")))
            };
            let key = match m.get("key") {
                None | Some(Json::Null) => Vec::new(),
                Some(Json::Array(a)) => a.iter().map(saved).collect::<Result<_, _>>()?,
                Some(_) => return Err(bad(&format!("step `{step}`: `key` is not a list"))),
            };
            Ok((
                step.clone(),
                Mark {
                    column: get("column")?,
                    value: get("value")?,
                    kind: Kind::read(m),
                    key,
                },
            ))
        })
        .collect()
}

/// Writes `marks` to `path`, keeping marks of steps not in this run.
pub fn save(path: &Path, marks: &[(String, Mark)]) -> Result<(), String> {
    let mut all = match load(path) {
        Ok(all) => all,
        Err(_) => {
            // A broken file (after --full): kept next to the new one.
            let _ = std::fs::rename(path, path.with_extension("json.broken"));
            Vec::new()
        }
    };
    for (step, m) in marks {
        all.retain(|(s, _)| s != step);
        all.push((step.clone(), m.clone()));
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let mut steps = Map::new();
    for (step, m) in all {
        let mut o = json!({"column": m.column, "value": m.value});
        m.kind.write(&mut o);
        if !m.key.is_empty() {
            o["key"] = m
                .key
                .iter()
                .map(|k| {
                    let mut j = json!({"column": k.column, "value": k.value});
                    k.kind.write(&mut j);
                    j
                })
                .collect();
        }
        steps.insert(step, o);
    }
    let text = serde_json::to_string_pretty(&json!({ "checkpoints": steps }))
        .expect("serializable")
        + "\n";
    // Write, flush to disk, then rename, so a crash never leaves half a file.
    let tmp = path.with_extension("json.tmp");
    let write = || -> std::io::Result<()> {
        use std::io::Write as _;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
#[path = "../tests/unit/checkpoint_tests.rs"]
mod tests;
