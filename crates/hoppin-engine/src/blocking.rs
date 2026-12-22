//! Steps that see all rows before they yield any (sort, group by) and
//! duplicate removal. Sorts and aggregates that outgrow their memory write
//! sorted runs to temporary files and merge them at the end.

#[cfg(test)]
#[path = "group_ignore_tests.rs"]
mod group_ignore_tests;

mod group_by_all;
pub use group_by_all::GroupByAll;

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use rust_decimal::Decimal;

use crate::expr::{DIV_SCALE, Expr, Num, dec_value, num, numeric};
use crate::spill::{DEFAULT_MEMORY, Key, Merge, Run, cmp_rows, cmp_values, row_size, value_size};
use crate::transform::{Outcome, Rows, Transform};

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

/// A sort column: name, descending, text without letter case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub name: String,
    pub desc: bool,
    pub ignore_case: bool,
}

impl SortKey {
    /// Ascending, with letter case.
    pub fn plain(name: &str) -> SortKey {
        SortKey {
            name: name.to_string(),
            desc: false,
            ignore_case: false,
        }
    }
}

/// Parses sort keys: `"区分"`, `"金額 desc"`, `"売上 日 asc"`,
/// `"名前 ignore-case"`, `"名前 desc ignore-case"`.
pub fn sort_key(s: &str) -> SortKey {
    let mut t = s.trim();
    let mut key = SortKey {
        name: String::new(),
        desc: false,
        ignore_case: false,
    };
    while let Some((name, word)) = t.rsplit_once(char::is_whitespace) {
        match word.to_ascii_lowercase().as_str() {
            "desc" | "descending" => key.desc = true,
            "asc" | "ascending" => {}
            "ignore-case" => key.ignore_case = true,
            _ => break,
        }
        t = name.trim_end();
    }
    key.name = t.to_string();
    key
}

/// Text that is equal for equal values (`1`, `1.0` and `1.00` are one
/// value), for grouping and duplicate detection.
pub fn key_text(values: &[&Value]) -> String {
    let mut s = String::new();
    key_text_into(&mut s, values.iter().copied());
    s
}

/// [`key_text`] appended to `s`, so that a buffer can be reused.
fn key_text_into<'a>(s: &mut String, values: impl Iterator<Item = &'a Value>) {
    for v in values {
        match v {
            Value::Null => s.push('\0'),
            Value::Bool(b) => s.push_str(if *b { "b1" } else { "b0" }),
            Value::Int(i) => {
                s.push('n');
                s.push_str(&i.to_string());
            }
            Value::Decimal(_) | Value::Float(_) => {
                s.push('n');
                let t = v.to_string();
                let t = if t.contains('.') {
                    t.trim_end_matches('0').trim_end_matches('.').to_string()
                } else {
                    t
                };
                s.push_str(if t == "-0" { "0" } else { &t });
            }
            Value::Text(t) => {
                s.push('t');
                s.push_str(t);
            }
            Value::Date(d) => {
                s.push('d');
                s.push_str(&d.to_string());
            }
            Value::Timestamp(t) => {
                s.push('s');
                s.push_str(&t.to_string());
            }
        }
        s.push('\u{1f}');
    }
}

/// Sorts rows by columns (stable: equal rows keep their order).
pub struct Sort {
    keys: Vec<SortKey>,
    resolved: Vec<Key>,
    buf: Vec<Row>,
    size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
}

impl Sort {
    /// `keys`: columns and their order. `memory`: bytes before spilling.
    pub fn new(keys: Vec<SortKey>, memory: Option<usize>) -> Sort {
        Sort {
            keys,
            resolved: Vec::new(),
            buf: Vec::new(),
            size: 0,
            budget: memory.unwrap_or(DEFAULT_MEMORY),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
        }
    }

    fn spill(&mut self) -> Result<(), DataError> {
        let keys = &self.resolved;
        self.buf
            .sort_by(|a, b| cmp_rows(keys, &a.values, &b.values));
        let run = Run::write(&self.dir, "sort", self.buf.drain(..))?;
        self.runs.push(run);
        self.size = 0;
        Ok(())
    }
}

impl Transform for Sort {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.resolved = self
            .keys
            .iter()
            .map(|k| {
                Ok(Key {
                    index: input
                        .index_of(&k.name)
                        .ok_or_else(|| missing(&k.name, input))?,
                    desc: k.desc,
                    ignore_case: k.ignore_case,
                })
            })
            .collect::<Result<_, DataError>>()?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.size += row_size(&row);
        self.buf.push(row);
        if self.size > self.budget {
            self.spill()?;
        }
        Ok(Outcome::Hold)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.runs.is_empty() {
            let keys = &self.resolved;
            let mut rows = std::mem::take(&mut self.buf);
            rows.sort_by(|a, b| cmp_rows(keys, &a.values, &b.values));
            return Ok(Box::new(rows.into_iter().map(Ok)));
        }
        if !self.buf.is_empty() {
            self.spill()?;
        }
        let mut merge = Merge::new(&self.runs, self.resolved.clone())?;
        Ok(Box::new(std::iter::from_fn(move || {
            merge.next_row().transpose()
        })))
    }
}

/// Keeps the first row of each combination of the columns (all columns if
/// none are given); later duplicates are left out.
pub struct Unique {
    names: Vec<String>,
    indices: Vec<usize>,
    seen: HashSet<String>,
}

impl Unique {
    pub fn new(names: Vec<String>) -> Unique {
        Unique {
            names,
            indices: Vec::new(),
            seen: HashSet::new(),
        }
    }
}

impl Transform for Unique {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = if self.names.is_empty() {
            (0..input.len()).collect()
        } else {
            self.names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?
        };
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let k = key_text(
            &self
                .indices
                .iter()
                .map(|&i| &row.values[i])
                .collect::<Vec<_>>(),
        );
        Ok(if self.seen.insert(k) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Hop Unique Rows keeps the first row in each consecutive run. It must
/// wait for the end of the run when a count column is requested.
pub struct UniqueConsecutive {
    names: Vec<String>,
    indices: Vec<usize>,
    count_column: Option<String>,
    ignore_case: Vec<String>,
    ignore_indices: Vec<usize>,
    previous: Option<Row>,
    count: i64,
}

impl UniqueConsecutive {
    pub fn new(names: Vec<String>, count_column: Option<String>) -> Self {
        Self {
            names,
            indices: Vec::new(),
            count_column,
            ignore_case: Vec::new(),
            ignore_indices: Vec::new(),
            previous: None,
            count: 0,
        }
    }

    pub fn with_ignore_case(mut self, names: Vec<String>) -> Self {
        self.ignore_case = names;
        self
    }

    fn output(&self, mut row: Row) -> Row {
        if self.count_column.is_some() {
            row.values.push(Value::Int(self.count));
        }
        row
    }
}

impl Transform for UniqueConsecutive {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = if self.names.is_empty() {
            (0..input.len()).collect()
        } else {
            self.names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?
        };
        self.ignore_indices = self.ignore_case.iter().map(|name| {
            let index = input.index_of(name).ok_or_else(|| missing(name, input))?;
            if !self.indices.contains(&index) {
                return Err(DataError::new(Location::default(), format!("unique-consecutive: ignore-case field `{name}` is not a comparison field")));
            }
            Ok(index)
        }).collect::<Result<_, _>>()?;
        let mut schema = input.clone();
        if let Some(name) = &self.count_column {
            if name.is_empty() || schema.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!("unique-consecutive: count field `{name}` is empty or already exists"),
                ));
            }
            schema.fields.push(Field::new(name, DataType::Integer));
        }
        Ok(schema)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        for &index in &self.ignore_indices {
            if matches!(&row.values[index], Value::Text(value) if !value.is_ascii()) {
                return Err(DataError::new(
                    Location::default(),
                    "unique-consecutive: ignore-case currently supports ASCII text only",
                ));
            }
        }
        if let Some(previous) = &self.previous {
            if self
                .indices
                .iter()
                .all(|&i| match (&previous.values[i], &row.values[i]) {
                    (Value::Text(a), Value::Text(b)) if self.ignore_indices.contains(&i) => {
                        a.eq_ignore_ascii_case(b)
                    }
                    (a, b) => cmp_values(a, b) == Ordering::Equal,
                })
            {
                self.count = self.count.checked_add(1).ok_or_else(|| {
                    DataError::new(Location::default(), "unique-consecutive: count overflow")
                })?;
                return Ok(Outcome::Hold);
            }
            let previous = self.previous.replace(row).expect("previous row exists");
            let output = self.output(previous);
            self.count = 1;
            Ok(Outcome::Keep(output))
        } else {
            self.previous = Some(row);
            self.count = 1;
            Ok(Outcome::Hold)
        }
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let last = self.previous.take().map(|row| self.output(row));
        Ok(Box::new(last.into_iter().map(Ok)))
    }
}

/// An aggregate function.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AggFn {
    Sum,
    /// Rows (`count()`).
    CountRows,
    /// Values that are not empty (`count(列)`).
    Count,
    CountDistinct,
    Avg,
    Min,
    Max,
    First,
    Last,
    Concat,
    /// The middle value (the mean of the two middle ones for an even
    /// count), as Hop's median.
    Median,
    /// Percentile in hundredths of a percent (9000 = 90 %), interpolated
    /// between neighbours as Hop does (position p × (n + 1)).
    Percentile(u32),
    /// Percentile by the nearest-rank method (a value of the group).
    NearestRank(u32),
    /// Population standard deviation.
    StdDev,
    /// Sample standard deviation (n − 1).
    StdDevSample,
    /// Hop sample deviation returns NaN for one non-null value.
    StdDevSampleHop,
    /// The first / last value, empty values included.
    FirstValue,
    LastValue,
}

const AGGS: &[(&str, AggFn)] = &[
    ("sum", AggFn::Sum),
    ("count", AggFn::Count),
    ("count_distinct", AggFn::CountDistinct),
    ("avg", AggFn::Avg),
    ("average", AggFn::Avg),
    ("min", AggFn::Min),
    ("max", AggFn::Max),
    ("first", AggFn::First),
    ("last", AggFn::Last),
    ("concat", AggFn::Concat),
    ("median", AggFn::Median),
    ("percentile", AggFn::Percentile(0)),
    ("percentile_nearest", AggFn::NearestRank(0)),
    ("stddev", AggFn::StdDev),
    ("stddev_sample", AggFn::StdDevSample),
    ("stddev_sample_hop", AggFn::StdDevSampleHop),
    ("first_value", AggFn::FirstValue),
    ("last_value", AggFn::LastValue),
];

/// One output column of a group-by.
#[derive(Debug, Clone, PartialEq)]
pub struct Aggregate {
    pub func: AggFn,
    pub column: Option<String>,
    /// Separator for `concat` (default `, `).
    pub separator: Option<String>,
}

/// Decode an aggregate column while distinguishing a quoted `*` from count(*).
fn aggregate_column(raw: &str) -> Result<(String, bool), String> {
    let raw = raw.trim();
    if let Some(body) = raw.strip_prefix('`') {
        let body = body
            .strip_suffix('`')
            .ok_or("unclosed aggregate column name")?;
        let mut chars = body.chars().peekable();
        let mut column = String::new();
        while let Some(c) = chars.next() {
            if c == '`' {
                if chars.next() != Some('`') {
                    return Err("aggregate column backticks must be doubled".into());
                }
                column.push('`');
            } else {
                column.push(c);
            }
        }
        Ok((column, true))
    } else {
        Ok((raw.to_string(), false))
    }
}

impl Aggregate {
    /// Parses `sum(金額)`, `count()`, `count(*)`, `count(備考)`,
    /// `count_distinct(顧客)`, `avg(x)`, `min(x)`, `max(x)`, `first(x)`,
    /// `last(x)`, `concat(x, '/')`.
    pub fn parse(s: &str) -> Result<Aggregate, String> {
        let t = s.trim();
        let open = t.find('(');
        let (Some(open), true) = (open, t.ends_with(')')) else {
            return Err(format!(
                "`{t}` is not an aggregate (for example sum(金額), count(), avg(単価), max(売上日))"
            ));
        };
        let name = t[..open].trim().to_ascii_lowercase();
        let inner = t[open + 1..t.len() - 1].trim();
        let Some(&(_, mut func)) = AGGS.iter().find(|(n, _)| *n == name) else {
            let hint = crate::suggest::closest(&name, AGGS.iter().map(|a| a.0))
                .map(|c| format!("did you mean `{c}`? "))
                .unwrap_or_default();
            return Err(format!(
                "unknown aggregate `{name}` ({hint}aggregates: sum, count, count_distinct, avg, min, max, first, last, first_value, last_value, concat, median, percentile, percentile_nearest, stddev, stddev_sample)"
            ));
        };
        let quoted_sep = || -> Option<(&str, String)> {
            let q = inner.chars().last().filter(|c| matches!(c, '\'' | '"'))?;
            let body = &inner[..inner.len() - 1];
            let start = body.rfind(q)?;
            let col = body[..start].trim_end().strip_suffix(',')?;
            Some((col.trim(), body[start + 1..].to_string()))
        };
        if let AggFn::Percentile(_) | AggFn::NearestRank(_) = func {
            let (c, p) = inner.rsplit_once(',').ok_or_else(|| {
                format!("`{t}`: give the column and the percent, for example {name}(金額, 90)")
            })?;
            let p: f64 = p
                .trim()
                .parse()
                .ok()
                .filter(|p| (0.0..=100.0).contains(p))
                .ok_or_else(|| format!("`{t}`: the percent must be a number from 0 to 100"))?;
            let hundredths = (p * 100.0).round() as u32;
            func = match func {
                AggFn::Percentile(_) => AggFn::Percentile(hundredths),
                _ => AggFn::NearestRank(hundredths),
            };
            let (c, quoted) = aggregate_column(c)?;
            if c.is_empty() || (!quoted && c == "*") {
                return Err(format!("`{t}`: {name}() needs a column"));
            }
            return Ok(Aggregate {
                func,
                column: Some(c),
                separator: None,
            });
        }
        let (col, sep) = if func == AggFn::Concat && inner.contains(',') {
            let (c, sep) = quoted_sep().ok_or_else(|| {
                format!(
                    "`{t}`: the separator must be text in quotes, for example concat(商品, ' / ')"
                )
            })?;
            (c, Some(sep))
        } else {
            (inner, None)
        };
        let (col, quoted) = aggregate_column(col)?;
        let column = match col.as_str() {
            "" if func == AggFn::Count && !quoted => {
                func = AggFn::CountRows;
                None
            }
            "*" if func == AggFn::Count && !quoted => {
                func = AggFn::CountRows;
                None
            }
            "" | "*" if !quoted => {
                return Err(format!(
                    "`{t}`: {name}() needs a column, for example {name}(金額)"
                ));
            }
            "" => return Err(format!("`{t}`: {name}() needs a column")),
            c => Some(c.to_string()),
        };
        Ok(Aggregate {
            func,
            column,
            separator: sep,
        })
    }
}

/// The running value of one aggregate for one group.
#[derive(Debug, Clone)]
enum State {
    Sum(Option<Num>),
    Count(i64),
    Distinct(BTreeSet<String>),
    Avg(Option<Num>, i64),
    Min(Value),
    Max(Value),
    First(Option<(i64, Value)>),
    Last(Option<(i64, Value)>),
    Concat(Vec<(i64, String)>),
    Values(Vec<Num>),
    StdDev(Variance),
}

/// Welford's running mean and sum of squared deviations. Spill runs keep
/// these three values so they can be merged without holding the input rows.
#[derive(Debug, Clone, Default)]
struct Variance {
    count: i64,
    mean: f64,
    squared_deviations: f64,
}

impl Variance {
    fn add(&mut self, value: f64) {
        self.count += 1;
        let delta = value - self.mean;
        self.mean = Self::weighted_mean(self.mean, value, delta, 1.0 / self.count as f64);
        self.squared_deviations += delta * (value - self.mean);
    }

    fn merge(&mut self, other: Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other;
            return;
        }
        let count = self.count + other.count;
        let delta = other.mean - self.mean;
        let weight = other.count as f64 / count as f64;
        self.mean = Self::weighted_mean(self.mean, other.mean, delta, weight);
        self.squared_deviations +=
            other.squared_deviations + delta * (delta * weight) * self.count as f64;
        self.count = count;
    }

    fn weighted_mean(left: f64, right: f64, delta: f64, weight: f64) -> f64 {
        if delta.is_infinite() && left.is_finite() && right.is_finite() {
            // Opposite, finite values can overflow their difference.
            left * (1.0 - weight) + right * weight
        } else {
            left + delta * weight
        }
    }

    fn result(self, sample: bool) -> Value {
        let denominator = self.count - i64::from(sample);
        if denominator <= 0 {
            return Value::Null;
        }
        Value::Float((self.squared_deviations / denominator as f64).sqrt())
    }
}

fn num_as_float(n: Num) -> f64 {
    match n {
        Num::Float(f) => f,
        Num::Int(i) => i as f64,
        Num::Dec(d) => d.to_string().parse().unwrap_or(f64::NAN),
    }
}

fn add(a: Option<Num>, b: Num) -> Result<Option<Num>, String> {
    let Some(a) = a else { return Ok(Some(b)) };
    Ok(Some(match (a, b) {
        (Num::Int(x), Num::Int(y)) => match x.checked_add(y) {
            Some(s) => Num::Int(s),
            None => Num::Dec(Decimal::from(x) + Decimal::from(y)),
        },
        (Num::Float(x), y) | (y, Num::Float(x)) => Num::Float(
            x + match y {
                Num::Float(f) => f,
                Num::Int(i) => i as f64,
                Num::Dec(d) => d.to_string().parse().unwrap_or(f64::NAN),
            },
        ),
        (x, y) => Num::Dec(
            x.dec()
                .zip(y.dec())
                .and_then(|(p, q)| p.checked_add(q))
                .ok_or("the sum is too large (28 digits at most)")?,
        ),
    }))
}

fn num_value(n: Option<Num>) -> Value {
    n.map(Num::value).unwrap_or(Value::Null)
}

fn value_num(v: &Value) -> Option<Num> {
    match v {
        Value::Int(i) => Some(Num::Int(*i)),
        Value::Float(f) => Some(Num::Float(*f)),
        Value::Decimal(s) => s.parse().ok().map(Num::Dec),
        _ => None,
    }
}

impl State {
    fn new(f: AggFn) -> State {
        match f {
            AggFn::Sum => State::Sum(None),
            AggFn::Count | AggFn::CountRows => State::Count(0),
            AggFn::CountDistinct => State::Distinct(BTreeSet::new()),
            AggFn::Avg => State::Avg(None, 0),
            AggFn::Min => State::Min(Value::Null),
            AggFn::Max => State::Max(Value::Null),
            AggFn::First | AggFn::FirstValue => State::First(None),
            AggFn::Last | AggFn::LastValue => State::Last(None),
            AggFn::Concat => State::Concat(Vec::new()),
            AggFn::Median | AggFn::Percentile(_) | AggFn::NearestRank(_) => {
                State::Values(Vec::new())
            }
            AggFn::StdDev | AggFn::StdDevSample | AggFn::StdDevSampleHop => {
                State::StdDev(Variance::default())
            }
        }
    }

    fn size(&self) -> usize {
        match self {
            State::Distinct(s) => s.iter().map(|t| t.len() + 40).sum(),
            State::Concat(v) => v.iter().map(|t| t.1.len() + 40).sum(),
            State::Values(v) => v.len() * 32,
            State::Min(v) | State::Max(v) => value_size(v),
            State::First(Some((_, v))) | State::Last(Some((_, v))) => value_size(v),
            _ => 0,
        }
    }

    /// Whether [`State::size`] goes through a list (then [`State::update`]
    /// tells how much it grew instead).
    fn is_list(&self) -> bool {
        matches!(
            self,
            State::Distinct(_) | State::Concat(_) | State::Values(_)
        )
    }

    /// Adds one row's value (`n`: the value as a number, for sum / avg).
    /// Returns how much [`State::size`] of a list state grew.
    fn update(&mut self, f: AggFn, v: &Value, n: Option<Num>, seq: i64) -> Result<usize, String> {
        match self {
            State::Sum(s) => {
                if let Some(n) = n {
                    *s = add(*s, n)?;
                }
            }
            State::Count(c) => {
                if f == AggFn::CountRows || !v.is_null() {
                    *c += 1;
                }
            }
            State::Distinct(set) => {
                if !v.is_null() {
                    let t = key_text(&[v]);
                    let grown = t.len() + 40;
                    if set.insert(t) {
                        return Ok(grown);
                    }
                }
            }
            State::Avg(s, c) => {
                if let Some(n) = n {
                    *s = add(*s, n)?;
                    *c += 1;
                }
            }
            State::Min(m) => {
                if !v.is_null() && (m.is_null() || cmp_values(v, m) == Ordering::Less) {
                    *m = v.clone();
                }
            }
            State::Max(m) => {
                if !v.is_null() && (m.is_null() || cmp_values(v, m) == Ordering::Greater) {
                    *m = v.clone();
                }
            }
            State::First(x) => {
                if (f == AggFn::FirstValue || !v.is_null())
                    && x.as_ref().is_none_or(|(s, _)| seq < *s)
                {
                    *x = Some((seq, v.clone()));
                }
            }
            State::Last(x) => {
                if (f == AggFn::LastValue || !v.is_null())
                    && x.as_ref().is_none_or(|(s, _)| seq > *s)
                {
                    *x = Some((seq, v.clone()));
                }
            }
            State::Concat(list) => {
                if !v.is_null() {
                    let t = v.to_string();
                    let grown = t.len() + 40;
                    list.push((seq, t));
                    return Ok(grown);
                }
            }
            State::Values(list) => {
                if let Some(n) = n {
                    list.push(n);
                    return Ok(32);
                }
            }
            State::StdDev(state) => {
                if let Some(n) = n {
                    state.add(num_as_float(n));
                }
            }
        }
        Ok(0)
    }

    /// Combines the state of the same group from another run.
    fn merge(&mut self, other: State) -> Result<(), String> {
        match (self, other) {
            (State::Sum(a), State::Sum(b)) => {
                if let Some(b) = b {
                    *a = add(*a, b)?;
                }
            }
            (State::Count(a), State::Count(b)) => *a += b,
            (State::Distinct(a), State::Distinct(b)) => a.extend(b),
            (State::Avg(a, c), State::Avg(b, d)) => {
                if let Some(b) = b {
                    *a = add(*a, b)?;
                }
                *c += d;
            }
            (State::Min(a), State::Min(b)) => {
                if !b.is_null() && (a.is_null() || cmp_values(&b, a) == Ordering::Less) {
                    *a = b;
                }
            }
            (State::Max(a), State::Max(b)) => {
                if !b.is_null() && (a.is_null() || cmp_values(&b, a) == Ordering::Greater) {
                    *a = b;
                }
            }
            (State::First(a), State::First(b)) => {
                if let Some(b) = b
                    && a.as_ref().is_none_or(|(s, _)| b.0 < *s)
                {
                    *a = Some(b);
                }
            }
            (State::Last(a), State::Last(b)) => {
                if let Some(b) = b
                    && a.as_ref().is_none_or(|(s, _)| b.0 > *s)
                {
                    *a = Some(b);
                }
            }
            (State::Concat(a), State::Concat(b)) => a.extend(b),
            (State::Values(a), State::Values(b)) => a.extend(b),
            (State::StdDev(a), State::StdDev(b)) => a.merge(b),
            _ => unreachable!("same aggregate"),
        }
        Ok(())
    }

    fn result(self, f: AggFn, separator: &str) -> Value {
        match self {
            State::Sum(s) => num_value(s),
            State::Count(c) => Value::Int(c),
            State::Distinct(s) => Value::Int(s.len() as i64),
            State::Avg(s, c) => match s {
                None => Value::Null,
                Some(Num::Float(f)) => Value::Float(f / c as f64),
                Some(n) => match n.dec() {
                    Some(d) => dec_value(
                        (d / Decimal::from(c))
                            .round_dp_with_strategy(
                                DIV_SCALE,
                                rust_decimal::RoundingStrategy::MidpointAwayFromZero,
                            )
                            .normalize(),
                    ),
                    None => Value::Null,
                },
            },
            State::Min(v) | State::Max(v) => v,
            State::StdDev(state) => {
                if f == AggFn::StdDevSampleHop && state.count == 1 {
                    Value::Float(f64::NAN)
                } else {
                    state.result(matches!(f, AggFn::StdDevSample | AggFn::StdDevSampleHop))
                }
            }
            State::Values(mut list) => {
                if list.is_empty() {
                    return Value::Null;
                }
                list.sort_by(|a, b| cmp_values(&a.value(), &b.value()));
                let len = list.len();
                if let AggFn::NearestRank(h) = f {
                    let rank = (h as f64 / 10000.0 * len as f64).ceil() as usize;
                    return list[rank.clamp(1, len) - 1].value();
                }
                if let AggFn::Percentile(h) = f {
                    let pos = h as f64 / 10000.0 * (len as f64 + 1.0);
                    if pos < 1.0 {
                        return Value::Float(num_as_float(list[0]));
                    }
                    if pos >= len as f64 {
                        return Value::Float(num_as_float(list[len - 1]));
                    }
                    let lo = pos.floor();
                    let (a, b) = (
                        num_as_float(list[lo as usize - 1]),
                        num_as_float(list[lo as usize]),
                    );
                    return Value::Float(a + (pos - lo) * (b - a));
                }
                let mid = list.len() / 2;
                if list.len() % 2 == 1 {
                    return list[mid].value();
                }
                let (a, b) = (list[mid - 1], list[mid]);
                match (a, b) {
                    (Num::Float(_), _) | (_, Num::Float(_)) => {
                        Value::Float((num_as_float(a) + num_as_float(b)) / 2.0)
                    }
                    _ => match a.dec().zip(b.dec()) {
                        Some((x, y)) => dec_value(((x + y) / Decimal::from(2)).normalize()),
                        None => Value::Null,
                    },
                }
            }
            State::First(x) | State::Last(x) => x.map(|(_, v)| v).unwrap_or(Value::Null),
            State::Concat(mut list) => {
                if list.is_empty() {
                    return Value::Null;
                }
                list.sort_by_key(|(s, _)| *s);
                Value::Text(
                    list.into_iter()
                        .map(|(_, t)| t)
                        .collect::<Vec<_>>()
                        .join(separator),
                )
            }
        }
    }

    /// The state as values, to write to a temporary file.
    fn encode(&self, out: &mut Vec<Value>) {
        let pair = |out: &mut Vec<Value>, x: &Option<(i64, Value)>| match x {
            Some((s, v)) => {
                out.push(Value::Int(*s));
                out.push(v.clone());
            }
            None => {
                out.push(Value::Null);
                out.push(Value::Null);
            }
        };
        match self {
            State::Sum(s) => out.push(num_value(*s)),
            State::Count(c) => out.push(Value::Int(*c)),
            State::Distinct(set) => {
                out.push(Value::Int(set.len() as i64));
                out.extend(set.iter().map(|t| Value::Text(t.clone())));
            }
            State::Avg(s, c) => {
                out.push(num_value(*s));
                out.push(Value::Int(*c));
            }
            State::Min(v) | State::Max(v) => out.push(v.clone()),
            State::First(x) | State::Last(x) => pair(out, x),
            State::Concat(list) => {
                out.push(Value::Int(list.len() as i64));
                for (s, t) in list {
                    out.push(Value::Int(*s));
                    out.push(Value::Text(t.clone()));
                }
            }
            State::Values(list) => {
                out.push(Value::Int(list.len() as i64));
                out.extend(list.iter().map(|n| n.value()));
            }
            State::StdDev(state) => out.extend([
                Value::Int(state.count),
                Value::Float(state.mean),
                Value::Float(state.squared_deviations),
            ]),
        }
    }

    fn decode(f: AggFn, it: &mut impl Iterator<Item = Value>) -> State {
        let mut next = || it.next().unwrap_or(Value::Null);
        let int = |v: Value| match v {
            Value::Int(i) => i,
            _ => 0,
        };
        let pair = |s: Value, v: Value| match s {
            Value::Int(s) => Some((s, v)),
            _ => None,
        };
        match f {
            AggFn::Sum => State::Sum(value_num(&next())),
            AggFn::Count | AggFn::CountRows => State::Count(int(next())),
            AggFn::CountDistinct => {
                let n = int(next());
                State::Distinct((0..n).map(|_| next().to_string()).collect())
            }
            AggFn::Avg => {
                let s = value_num(&next());
                State::Avg(s, int(next()))
            }
            AggFn::Min => State::Min(next()),
            AggFn::Max => State::Max(next()),
            AggFn::First | AggFn::FirstValue => State::First(pair(next(), next())),
            AggFn::Last | AggFn::LastValue => State::Last(pair(next(), next())),
            AggFn::Concat => {
                let n = int(next());
                State::Concat((0..n).map(|_| (int(next()), next().to_string())).collect())
            }
            AggFn::Median | AggFn::Percentile(_) | AggFn::NearestRank(_) => {
                let n = int(next());
                State::Values((0..n).filter_map(|_| value_num(&next())).collect())
            }
            AggFn::StdDev | AggFn::StdDevSample | AggFn::StdDevSampleHop => {
                let count = int(next());
                let mean = value_num(&next()).map_or(0.0, num_as_float);
                let squared_deviations = value_num(&next()).map_or(0.0, num_as_float);
                State::StdDev(Variance {
                    count,
                    mean,
                    squared_deviations,
                })
            }
        }
    }
}

/// Groups rows by columns and computes aggregates per group. One row per
/// group, ordered by the group columns; without group columns, one row for
/// all rows.
pub struct GroupBy {
    group: Vec<String>,
    aggs: Vec<(String, Aggregate)>,
    ignore_field: Option<String>,
    ignore_index: Option<usize>,
    keys: Vec<usize>,
    cols: Vec<Option<usize>>,
    out_types: Vec<DataType>,
    groups: HashMap<String, usize>,
    states: Vec<(Vec<Value>, Vec<State>)>,
    /// Buffers reused from row to row.
    key_buf: String,
    nums: Vec<Option<Num>>,
    size: usize,
    budget: usize,
    dir: PathBuf,
    runs: Vec<Run>,
    seq: i64,
}

impl GroupBy {
    pub fn new(
        group: Vec<String>,
        aggs: Vec<(String, Aggregate)>,
        memory: Option<usize>,
    ) -> GroupBy {
        GroupBy {
            group,
            aggs,
            ignore_field: None,
            ignore_index: None,
            keys: Vec::new(),
            cols: Vec::new(),
            out_types: Vec::new(),
            groups: HashMap::new(),
            states: Vec::new(),
            key_buf: String::new(),
            nums: Vec::new(),
            size: 0,
            budget: memory.unwrap_or(DEFAULT_MEMORY),
            dir: std::env::temp_dir(),
            runs: Vec::new(),
            seq: 0,
        }
    }

    pub fn with_ignore_field(mut self, field: Option<String>) -> Self {
        self.ignore_field = field;
        self
    }

    fn key_order(&self) -> Vec<Key> {
        (0..self.keys.len())
            .map(|index| Key {
                index,
                desc: false,
                ignore_case: false,
            })
            .collect()
    }

    /// The groups so far as rows (key values, then encoded states), in key
    /// order.
    fn take_sorted(&mut self) -> Vec<Row> {
        let order = self.key_order();
        let mut rows: Vec<Row> = std::mem::take(&mut self.states)
            .into_iter()
            .map(|(key, states)| {
                let mut values = key;
                for s in &states {
                    s.encode(&mut values);
                }
                Row { row: 0, values }
            })
            .collect();
        rows.sort_by(|a, b| cmp_rows(&order, &a.values, &b.values));
        self.groups.clear();
        self.size = 0;
        rows
    }

    fn spill(&mut self) -> Result<(), DataError> {
        let rows = self.take_sorted();
        self.runs.push(Run::write(&self.dir, "group", rows)?);
        Ok(())
    }

    fn split(&self, row: Row) -> (Vec<Value>, Vec<State>) {
        let k = self.keys.len();
        let mut it = row.values.into_iter();
        let key: Vec<Value> = it.by_ref().take(k).collect();
        let states = self
            .aggs
            .iter()
            .map(|(_, a)| State::decode(a.func, &mut it))
            .collect();
        (key, states)
    }

    fn output(&self, key: Vec<Value>, states: Vec<State>) -> Row {
        let mut values = key;
        for ((s, (_, a)), ty) in states.into_iter().zip(&self.aggs).zip(&self.out_types) {
            let v = s.result(a.func, a.separator.as_deref().unwrap_or(", "));
            values.push(crate::expr::conform_into(v, *ty));
        }
        Row { row: 0, values }
    }
}

impl Transform for GroupBy {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.ignore_index = match &self.ignore_field {
            Some(name) => {
                let i = input.index_of(name).ok_or_else(|| missing(name, input))?;
                if input.fields[i].ty != DataType::Boolean {
                    return Err(DataError::new(
                        Location::default(),
                        format!("ignored aggregation field `{name}` must be boolean"),
                    ));
                }
                for (name, a) in &self.aggs {
                    if !matches!(
                        a.func,
                        AggFn::Sum
                            | AggFn::Avg
                            | AggFn::Min
                            | AggFn::Max
                            | AggFn::Count
                            | AggFn::CountRows
                            | AggFn::First
                            | AggFn::Last
                            | AggFn::FirstValue
                            | AggFn::LastValue
                            | AggFn::StdDev
                            | AggFn::StdDevSample
                            | AggFn::StdDevSampleHop
                    ) {
                        return Err(DataError::new(
                            Location::default(),
                            format!("aggregate `{name}` is not supported with ignored rows"),
                        ));
                    }
                }
                Some(i)
            }
            None => None,
        };
        let mut fields = Vec::new();
        self.keys.clear();
        for g in &self.group {
            let i = input.index_of(g).ok_or_else(|| missing(g, input))?;
            self.keys.push(i);
            fields.push(input.fields[i].clone());
        }
        self.cols.clear();
        self.out_types.clear();
        for (name, a) in &self.aggs {
            let col = match &a.column {
                Some(c) => Some(input.index_of(c).ok_or_else(|| {
                    DataError::new(
                        Location::default(),
                        format!("`{name}`: {}", crate::suggest::unknown_column(c, input)),
                    )
                })?),
                None => None,
            };
            let ty = col.map(|i| input.fields[i].ty).unwrap_or(DataType::Integer);
            let out = match a.func {
                AggFn::Sum => numeric(ty),
                AggFn::Avg | AggFn::Median if ty == DataType::Float => DataType::Float,
                AggFn::Median if ty == DataType::Integer => DataType::Decimal {
                    precision: 38,
                    scale: 1,
                },
                AggFn::Median => match ty {
                    DataType::Decimal { scale, .. } => DataType::Decimal {
                        precision: 38,
                        scale: (scale + 1).min(28),
                    },
                    other => other,
                },
                AggFn::Avg => DataType::Decimal {
                    precision: 38,
                    scale: DIV_SCALE as u8,
                },
                AggFn::Count | AggFn::CountRows | AggFn::CountDistinct => DataType::Integer,
                AggFn::Min
                | AggFn::Max
                | AggFn::First
                | AggFn::Last
                | AggFn::FirstValue
                | AggFn::LastValue
                | AggFn::NearestRank(_) => ty,
                AggFn::Percentile(_)
                | AggFn::StdDev
                | AggFn::StdDevSample
                | AggFn::StdDevSampleHop => DataType::Float,
                AggFn::Concat => DataType::String,
            };
            if fields.iter().any(|f: &Field| f.name == *name) {
                return Err(DataError::new(
                    Location::default(),
                    format!(
                        "column `{name}` is both a group column and an aggregate; give the aggregate another name"
                    ),
                ));
            }
            fields.push(Field {
                name: name.clone(),
                ty: out,
                nullable: true,
            });
            self.cols.push(col);
            self.out_types.push(out);
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let ignored = self
            .ignore_index
            .is_some_and(|i| matches!(row.values[i], Value::Bool(true)));
        // Excluded rows still create their group, but never validate or add
        // aggregate values. This preserves groups whose every row is ignored.
        if ignored {
            let key_vals: Vec<&Value> = self.keys.iter().map(|&i| &row.values[i]).collect();
            let key = key_text(&key_vals);
            if !self.groups.contains_key(&key) {
                let values: Vec<Value> = key_vals.into_iter().cloned().collect();
                self.size += 64 + key.len() + values.iter().map(value_size).sum::<usize>();
                self.states.push((
                    values,
                    self.aggs.iter().map(|(_, a)| State::new(a.func)).collect(),
                ));
                self.groups.insert(key, self.states.len() - 1);
            }
            if self.size > self.budget {
                self.spill()?;
            }
            return Ok(Outcome::Hold);
        }
        // Numbers first, so a bad value rejects the row before any group
        // changes.
        let mut nums = std::mem::take(&mut self.nums);
        nums.clear();
        for ((name, a), col) in self.aggs.iter().zip(&self.cols) {
            let n = match (a.func, col) {
                (
                    AggFn::Sum
                    | AggFn::Avg
                    | AggFn::Median
                    | AggFn::Percentile(_)
                    | AggFn::NearestRank(_)
                    | AggFn::StdDev
                    | AggFn::StdDevSample
                    | AggFn::StdDevSampleHop,
                    Some(i),
                ) => {
                    // The column name is only needed for the reason: not
                    // copied for every row.
                    let number = num(&Expr::Lit(Value::Null), &row.values[*i]).or_else(|_| {
                        let e =
                            Expr::Idx(*i, a.column.clone().unwrap_or_default(), DataType::String);
                        num(&e, &row.values[*i])
                    });
                    match number {
                        Ok(n) => n,
                        Err(reason) => {
                            return Ok(Outcome::Reject {
                                column: a.column.clone(),
                                reason: format!("{name}: {reason}"),
                                row,
                            });
                        }
                    }
                }
                _ => None,
            };
            nums.push(n);
        }
        self.key_buf.clear();
        key_text_into(&mut self.key_buf, self.keys.iter().map(|&i| &row.values[i]));
        let at = match self.groups.get(self.key_buf.as_str()) {
            Some(&at) => at,
            None => {
                let k = self.key_buf.clone();
                let key: Vec<Value> = self.keys.iter().map(|&i| row.values[i].clone()).collect();
                self.size += 64 + k.len() + key.iter().map(value_size).sum::<usize>();
                self.states.push((
                    key,
                    self.aggs.iter().map(|(_, a)| State::new(a.func)).collect(),
                ));
                self.groups.insert(k, self.states.len() - 1);
                self.states.len() - 1
            }
        };
        self.seq += 1;
        let seq = self.seq;
        let states = &mut self.states[at].1;
        for (((s, (_, a)), col), n) in states
            .iter_mut()
            .zip(&self.aggs)
            .zip(&self.cols)
            .zip(nums.iter().copied())
        {
            let v = col.map(|i| &row.values[i]).unwrap_or(&Value::Null);
            // A list's size is the sum over its items: not worked out
            // again for every row.
            let list = s.is_list();
            let before = if list { 0 } else { s.size() };
            let grown = s
                .update(a.func, v, n, seq)
                .map_err(|reason| DataError::new(Location::default(), reason))?;
            self.size += if list {
                grown
            } else {
                s.size().saturating_sub(before)
            };
        }
        self.nums = nums;
        if self.size > self.budget {
            self.spill()?;
        }
        Ok(Outcome::Hold)
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        if self.states.is_empty() && self.runs.is_empty() && self.keys.is_empty() {
            // No group columns: one row, also for no input.
            let states = self.aggs.iter().map(|(_, a)| State::new(a.func)).collect();
            let row = self.output(Vec::new(), states);
            return Ok(Box::new(std::iter::once(Ok(row))));
        }
        if self.runs.is_empty() {
            let rows = self.take_sorted();
            let out: Vec<Row> = rows
                .into_iter()
                .map(|r| {
                    let (k, s) = self.split(r);
                    self.output(k, s)
                })
                .collect();
            return Ok(Box::new(out.into_iter().map(Ok)));
        }
        if !self.states.is_empty() {
            self.spill()?;
        }
        let this: &GroupBy = self;
        let order = this.key_order();
        let mut merge = Merge::new(&this.runs, order.clone())?;
        let mut pending: Option<(Vec<Value>, Vec<State>)> = None;
        let mut done = false;
        // Groups come out of the merge in key order; equal keys from
        // different runs are combined.
        Ok(Box::new(std::iter::from_fn(move || {
            loop {
                if done {
                    return None;
                }
                let r = match merge.next_row() {
                    Err(e) => {
                        done = true;
                        return Some(Err(e));
                    }
                    Ok(None) => {
                        done = true;
                        return pending.take().map(|(k, s)| Ok(this.output(k, s)));
                    }
                    Ok(Some(r)) => r,
                };
                let (k, s) = this.split(r);
                match &mut pending {
                    Some((pk, ps)) if cmp_rows(&order, pk, &k) == Ordering::Equal => {
                        for (a, b) in ps.iter_mut().zip(s) {
                            if let Err(e) = a.merge(b) {
                                done = true;
                                return Some(Err(DataError::new(Location::default(), e)));
                            }
                        }
                    }
                    _ => {
                        if let Some((pk, ps)) = pending.replace((k, s)) {
                            return Some(Ok(this.output(pk, ps)));
                        }
                    }
                }
            }
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn schema() -> Schema {
        Schema::new(vec![
            Field::new("区分", DataType::String),
            Field::new("金額", DataType::Integer),
            Field::new("備考", DataType::String),
        ])
    }

    fn rows() -> Vec<Row> {
        [
            ("B", 300, "x"),
            ("A", 100, ""),
            ("B", -50, "y"),
            ("A", 20, "z"),
            ("C", 7, "w"),
        ]
        .iter()
        .enumerate()
        .map(|(i, (k, n, b))| Row {
            row: i as u64 + 1,
            values: vec![
                t(k),
                Value::Int(*n),
                if b.is_empty() { Value::Null } else { t(b) },
            ],
        })
        .collect()
    }

    fn run(tr: &mut dyn Transform) -> Vec<Vec<String>> {
        tr.output_schema(&schema()).unwrap();
        for r in rows() {
            assert_eq!(tr.apply(r).unwrap(), Outcome::Hold);
        }
        tr.finish()
            .unwrap()
            .map(|r| r.unwrap().values.iter().map(ToString::to_string).collect())
            .collect()
    }

    #[test]
    fn sorts_in_memory_and_on_disk() {
        for memory in [None, Some(1)] {
            let mut s = Sort::new(vec![sort_key("区分"), sort_key("金額 desc")], memory);
            let got = run(&mut s);
            assert_eq!(
                got.iter()
                    .map(|r| format!("{}{}", r[0], r[1]))
                    .collect::<Vec<_>>(),
                ["A100", "A20", "B300", "B-50", "C7"],
                "memory {memory:?}"
            );
            if memory.is_some() {
                assert_eq!(s.runs.len(), 5);
            }
        }
    }

    #[test]
    fn sorts_text_without_letter_case() {
        assert_eq!(
            sort_key("名前 desc ignore-case"),
            SortKey {
                name: "名前".into(),
                desc: true,
                ignore_case: true
            }
        );
        assert_eq!(sort_key("売上 日 asc"), SortKey::plain("売上 日"));
        let schema = Schema::new(vec![Field::new("name", DataType::String)]);
        for (key, want) in [
            ("name", ["Hop", "Spark", "flink"]),
            ("name ignore-case", ["flink", "Hop", "Spark"]),
            ("name desc ignore-case", ["Spark", "Hop", "flink"]),
        ] {
            for memory in [None, Some(1)] {
                let mut s = Sort::new(vec![sort_key(key)], memory);
                s.output_schema(&schema).unwrap();
                for t in ["Spark", "flink", "Hop"] {
                    s.apply(Row {
                        row: 1,
                        values: vec![Value::Text(t.into())],
                    })
                    .unwrap();
                }
                let got: Vec<String> = s
                    .finish()
                    .unwrap()
                    .map(|r| r.unwrap().values[0].to_string())
                    .collect();
                assert_eq!(got, want, "{key} {memory:?}");
            }
        }
    }

    #[test]
    fn groups_in_memory_and_on_disk() {
        let aggs = || {
            [
                "sum(金額)",
                "count()",
                "count(備考)",
                "avg(金額)",
                "min(金額)",
                "max(金額)",
                "first(備考)",
                "last(備考)",
                "concat(備考, '/')",
            ]
            .iter()
            .enumerate()
            .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
            .collect::<Vec<_>>()
        };
        for memory in [None, Some(1)] {
            let mut g = GroupBy::new(vec!["区分".into()], aggs(), memory);
            let got = run(&mut g);
            assert_eq!(
                got,
                [
                    ["A", "120", "2", "1", "60", "20", "100", "z", "z", "z"],
                    ["B", "250", "2", "2", "125", "-50", "300", "x", "y", "x/y"],
                    ["C", "7", "1", "1", "7", "7", "7", "w", "w", "w"],
                ],
                "memory {memory:?}"
            );
        }
        let mut total = GroupBy::new(vec![], aggs(), None);
        total.output_schema(&schema()).unwrap();
        let got: Vec<Row> = total.finish().unwrap().map(Result::unwrap).collect();
        assert_eq!(got.len(), 1, "one row without input");
        assert_eq!(got[0].values[1], Value::Int(0));
        assert_eq!(got[0].values[0], Value::Null);
    }

    #[test]
    fn statistics_per_group() {
        let aggs = [
            "median(金額)",
            "percentile(金額, 90)",
            "percentile_nearest(金額, 50)",
            "stddev(金額)",
            "stddev_sample(金額)",
            "first_value(備考)",
            "last_value(備考)",
        ]
        .iter()
        .enumerate()
        .map(|(i, a)| (format!("a{i}"), Aggregate::parse(a).unwrap()))
        .collect::<Vec<_>>();
        for memory in [None, Some(1)] {
            let mut g = GroupBy::new(vec!["区分".into()], aggs.clone(), memory);
            let got = run(&mut g);
            assert_eq!(
                got,
                [
                    ["A", "60", "100", "20", "40", "56.568542494923804", "", "z"],
                    [
                        "B",
                        "125",
                        "300",
                        "-50",
                        "175",
                        "247.48737341529164",
                        "x",
                        "y"
                    ],
                    ["C", "7", "7", "7", "0", "", "w", "w"],
                ],
                "memory {memory:?}"
            );
        }
        assert!(Aggregate::parse("percentile(金額)").is_err());
        assert!(Aggregate::parse("percentile(金額, 101)").is_err());
    }

    #[test]
    fn standard_deviation_keeps_fixed_size_state() {
        let mut whole = State::new(AggFn::StdDev);
        let mut right = State::new(AggFn::StdDev);
        let mut left = State::new(AggFn::StdDev);
        let count = 4_096_i64;
        let offset = 1_000_000_000_000_i64;
        for i in 0..count {
            let n = Num::Int(offset + i);
            let value = n.value();
            whole.update(AggFn::StdDev, &value, Some(n), i).unwrap();
            let part = if i < count / 4 { &mut left } else { &mut right };
            part.update(AggFn::StdDev, &value, Some(n), i).unwrap();
        }
        let mut encoded = Vec::new();
        right.encode(&mut encoded);
        assert_eq!(encoded.len(), 3);
        let restored = State::decode(AggFn::StdDev, &mut encoded.into_iter());
        left.merge(restored).unwrap();

        // Population variance of the consecutive integers 0..count.
        let population = ((count * count - 1) as f64 / 12.0).sqrt();
        let sample = population * (count as f64 / (count - 1) as f64).sqrt();
        for (state, f, expected) in [
            (whole, AggFn::StdDev, population),
            (left, AggFn::StdDevSample, sample),
        ] {
            let Value::Float(actual) = state.result(f, "") else {
                panic!("expected a float");
            };
            assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
        }

        let mut empty = State::new(AggFn::StdDev);
        empty.update(AggFn::StdDev, &Value::Null, None, 0).unwrap();
        assert_eq!(empty.result(AggFn::StdDev, ""), Value::Null);

        let mut extremes = Variance::default();
        extremes.add(f64::MAX);
        extremes.add(-f64::MAX);
        assert_eq!(extremes.result(false), Value::Float(f64::INFINITY));
    }

    #[test]
    fn hop_sample_standard_deviation_keeps_singleton_nan_distinct_from_null() {
        let empty = State::new(AggFn::StdDevSampleHop);
        assert_eq!(empty.result(AggFn::StdDevSampleHop, ""), Value::Null);
        let mut single = State::new(AggFn::StdDevSampleHop);
        single
            .update(AggFn::StdDevSampleHop, &Value::Int(7), Some(Num::Int(7)), 0)
            .unwrap();
        let mut encoded = Vec::new();
        single.encode(&mut encoded);
        let restored = State::decode(AggFn::StdDevSampleHop, &mut encoded.into_iter());
        assert!(
            matches!(restored.result(AggFn::StdDevSampleHop, ""), Value::Float(v) if v.is_nan())
        );
        assert_eq!(single.result(AggFn::StdDevSample, ""), Value::Null);
    }

    #[test]
    fn group_by_rejects_text_it_cannot_add() {
        let mut g = GroupBy::new(
            vec![],
            vec![("合計".into(), Aggregate::parse("sum(備考)").unwrap())],
            None,
        );
        g.output_schema(&schema()).unwrap();
        let o = g.apply(rows().remove(0)).unwrap();
        let Outcome::Reject { reason, column, .. } = o else {
            panic!("{o:?}")
        };
        assert_eq!(column.as_deref(), Some("備考"));
        assert!(
            reason.contains("合計: column `備考` is `x`, not a number"),
            "{reason}"
        );
    }

    #[test]
    fn unique_and_keys() {
        let mut u = Unique::new(vec!["区分".into()]);
        u.output_schema(&schema()).unwrap();
        let kept: Vec<String> = rows()
            .into_iter()
            .filter_map(|r| match u.apply(r).unwrap() {
                Outcome::Keep(r) => Some(r.values[1].to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(kept, ["300", "100", "7"]);
        assert_eq!(
            key_text(&[&Value::Int(1)]),
            key_text(&[&Value::Decimal("1.00".into())])
        );
        assert_ne!(key_text(&[&t("1")]), key_text(&[&Value::Int(1)]));
    }

    #[test]
    fn unique_consecutive_keeps_separate_runs_and_counts() {
        let schema = Schema::new(vec![
            Field::new("key", DataType::String),
            Field::new("value", DataType::String),
        ]);
        let mut step = UniqueConsecutive::new(vec!["key".into()], Some("n".into()));
        let output = step.output_schema(&schema).unwrap();
        assert_eq!(output.fields[2].ty, DataType::Integer);
        let mut results = Vec::new();
        for (i, (key, value)) in [
            ("a", "first"),
            ("a", "second"),
            ("b", "third"),
            ("a", "last"),
        ]
        .iter()
        .enumerate()
        {
            let row = Row {
                row: i as u64,
                values: vec![t(key), t(value)],
            };
            if let Outcome::Keep(row) = step.apply(row).unwrap() {
                results.push(row);
            }
        }
        results.extend(step.finish().unwrap().map(Result::unwrap));
        assert_eq!(
            results.iter().map(|r| &r.values).collect::<Vec<_>>(),
            vec![
                &vec![t("a"), t("first"), Value::Int(2)],
                &vec![t("b"), t("third"), Value::Int(1)],
                &vec![t("a"), t("last"), Value::Int(1)],
            ]
        );
        assert!(step.finish().unwrap().next().is_none());
        assert!(
            UniqueConsecutive::new(vec!["missing".into()], None)
                .output_schema(&schema)
                .is_err()
        );
        assert!(
            UniqueConsecutive::new(vec![], Some("key".into()))
                .output_schema(&schema)
                .is_err()
        );
    }

    #[test]
    fn unique_consecutive_ignore_case_checks_text_and_field_selection() {
        let schema = Schema::new(vec![
            Field::new("key", DataType::String),
            Field::new("other", DataType::String),
        ]);
        let mut step =
            UniqueConsecutive::new(vec!["key".into()], None).with_ignore_case(vec!["key".into()]);
        step.output_schema(&schema).unwrap();
        let row = |key: Value| Row {
            row: 1,
            values: vec![key, t("unchanged")],
        };
        assert!(matches!(step.apply(row(t("ABC"))).unwrap(), Outcome::Hold));
        assert!(matches!(step.apply(row(t("abc"))).unwrap(), Outcome::Hold));
        assert!(
            step.apply(row(t("東京")))
                .unwrap_err()
                .to_string()
                .contains("ASCII")
        );
        assert!(
            UniqueConsecutive::new(vec!["key".into()], None)
                .with_ignore_case(vec!["other".into()])
                .output_schema(&schema)
                .is_err()
        );
        let mut nulls = UniqueConsecutive::new(vec!["key".into()], Some("n".into()))
            .with_ignore_case(vec!["key".into()]);
        nulls.output_schema(&schema).unwrap();
        assert!(matches!(
            nulls.apply(row(Value::Null)).unwrap(),
            Outcome::Hold
        ));
        assert!(matches!(
            nulls.apply(row(Value::Null)).unwrap(),
            Outcome::Hold
        ));
        assert_eq!(
            nulls.finish().unwrap().next().unwrap().unwrap().values[2],
            Value::Int(2)
        );
    }

    #[test]
    fn unique_consecutive_compares_all_columns_by_default() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
        ]);
        let mut step = UniqueConsecutive::new(vec![], None);
        assert_eq!(step.output_schema(&schema).unwrap(), schema);
        let rows = [
            vec![Value::Null, t("x")],
            vec![Value::Null, t("x")],
            vec![Value::Null, t("y")],
            vec![Value::Null, t("x")],
        ];
        let mut output = Vec::new();
        for values in rows {
            if let Outcome::Keep(row) = step.apply(Row { row: 1, values }).unwrap() {
                output.push(row.values);
            }
        }
        output.extend(step.finish().unwrap().map(|row| row.unwrap().values));
        assert_eq!(
            output,
            vec![
                vec![Value::Null, t("x")],
                vec![Value::Null, t("y")],
                vec![Value::Null, t("x")]
            ]
        );
    }

    #[test]
    fn aggregate_errors() {
        assert!(
            Aggregate::parse("summ(金額)")
                .unwrap_err()
                .contains("did you mean `sum`")
        );
        assert!(
            Aggregate::parse("金額")
                .unwrap_err()
                .contains("not an aggregate")
        );
        assert!(
            Aggregate::parse("sum()")
                .unwrap_err()
                .contains("needs a column")
        );
        assert!(
            Aggregate::parse("concat(a, /)")
                .unwrap_err()
                .contains("in quotes")
        );
        assert_eq!(
            Aggregate::parse("concat(`a, b`, ', ')").unwrap(),
            Aggregate {
                func: AggFn::Concat,
                column: Some("a, b".into()),
                separator: Some(", ".into()),
            }
        );
        assert_eq!(Aggregate::parse("count(*)").unwrap().func, AggFn::CountRows);
        let star = Aggregate::parse("count(`*`)").unwrap();
        assert_eq!(star.func, AggFn::Count);
        assert_eq!(star.column.as_deref(), Some("*"));
        assert_eq!(
            Aggregate::parse("sum(```sales```) ")
                .unwrap()
                .column
                .as_deref(),
            Some("`sales`")
        );
        assert_eq!(
            Aggregate::parse("percentile(`a``b, c`, 50)")
                .unwrap()
                .column
                .as_deref(),
            Some("a`b, c")
        );
        assert!(Aggregate::parse("sum(`unclosed)").is_err());
    }
}
