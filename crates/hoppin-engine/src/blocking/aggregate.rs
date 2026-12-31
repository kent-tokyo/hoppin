//! Aggregate functions and their running state.

use super::*;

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
    /// Each value once, in ascending order, as Hop's CONCAT_DISTINCT.
    ConcatDistinct,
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
    /// The average as Hop rounds it for BigNumber: to as many significant
    /// digits as the sum has.
    AvgHop,
    /// The first / last value, empty values included.
    FirstValue,
    LastValue,
}

pub(super) const AGGS: &[(&str, AggFn)] = &[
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
    ("concat_distinct", AggFn::ConcatDistinct),
    ("median", AggFn::Median),
    ("percentile", AggFn::Percentile(0)),
    ("percentile_nearest", AggFn::NearestRank(0)),
    ("stddev", AggFn::StdDev),
    ("stddev_sample", AggFn::StdDevSample),
    ("stddev_sample_hop", AggFn::StdDevSampleHop),
    ("avg_hop", AggFn::AvgHop),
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

/// Hop's BigNumber division of a sum by a count: as many significant digits
/// as the longer of the two has, half even; a whole result has no places.
fn hop_mean(exact: Decimal, sum: Decimal, count: i64) -> Decimal {
    let digits = |n: u128| n.checked_ilog10().unwrap_or(0) + 1;
    let precision = digits(sum.mantissa().unsigned_abs()).max(digits(count.unsigned_abs() as u128));
    let mut mean = exact
        .round_sf_with_strategy(
            precision,
            rust_decimal::RoundingStrategy::MidpointNearestEven,
        )
        .unwrap_or(exact)
        .normalize();
    if mean.fract().is_zero() {
        return mean.trunc();
    }
    // An exact quotient keeps the places of the sum.
    if mean.scale() < sum.scale() && mean.checked_mul(Decimal::from(count)) == Some(sum) {
        mean.rescale(sum.scale());
    }
    mean
}

/// Decode an aggregate column while distinguishing a quoted `*` from count(*).
pub(super) fn aggregate_column(raw: &str) -> Result<(String, bool), String> {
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
            // Back to the opening quote; a doubled quote is one of the text.
            let mut rest = body;
            let mut sep = Vec::new();
            let start = loop {
                let c = rest.chars().next_back()?;
                rest = &rest[..rest.len() - c.len_utf8()];
                if c == q {
                    match rest.strip_suffix(q) {
                        Some(before) => rest = before,
                        None => break rest.len(),
                    }
                }
                sep.push(c);
            };
            let col = body[..start].trim_end().strip_suffix(',')?;
            Some((col.trim(), sep.iter().rev().collect()))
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
        let (col, sep) =
            if matches!(func, AggFn::Concat | AggFn::ConcatDistinct) && inner.contains(',') {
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
pub(super) enum State {
    Sum(Option<Num>),
    Count(i64),
    Distinct(BTreeSet<String>),
    Avg(Option<Num>, i64),
    Min(Value),
    Max(Value),
    First(Option<(i64, Value)>),
    Last(Option<(i64, Value)>),
    Concat(Vec<(i64, String)>),
    /// Sorted, each value once.
    Sorted(Vec<Value>),
    Values(Vec<Num>),
    StdDev(Variance),
}

/// Welford's running mean and sum of squared deviations. Spill runs keep
/// these three values so they can be merged without holding the input rows.
#[derive(Debug, Clone, Default)]
pub(super) struct Variance {
    pub(super) count: i64,
    pub(super) mean: f64,
    pub(super) squared_deviations: f64,
}

impl Variance {
    pub(super) fn add(&mut self, value: f64) {
        self.count += 1;
        let delta = value - self.mean;
        self.mean = Self::weighted_mean(self.mean, value, delta, 1.0 / self.count as f64);
        self.squared_deviations += delta * (value - self.mean);
    }

    pub(super) fn merge(&mut self, other: Self) {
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

    pub(super) fn weighted_mean(left: f64, right: f64, delta: f64, weight: f64) -> f64 {
        if delta.is_infinite() && left.is_finite() && right.is_finite() {
            // Opposite, finite values can overflow their difference.
            left * (1.0 - weight) + right * weight
        } else {
            left + delta * weight
        }
    }

    pub(super) fn result(self, sample: bool) -> Value {
        let denominator = self.count - i64::from(sample);
        if denominator <= 0 {
            return Value::Null;
        }
        Value::Float((self.squared_deviations / denominator as f64).sqrt())
    }
}

pub(super) fn num_as_float(n: Num) -> f64 {
    n.float()
}

pub(super) fn add(a: Option<Num>, b: Num) -> Result<Option<Num>, String> {
    let Some(a) = a else { return Ok(Some(b)) };
    Ok(Some(match (a, b) {
        (Num::Int(x), Num::Int(y)) => match x.checked_add(y) {
            Some(s) => Num::Int(s),
            None => Num::Dec(Decimal::from(x) + Decimal::from(y)),
        },
        (Num::Float(x), y) | (y, Num::Float(x)) => Num::Float(x + y.float()),
        (x, y) => {
            if let Some(sum) = x.dec().zip(y.dec()).and_then(|(p, q)| exact_add(p, q)) {
                Num::Dec(sum)
            } else {
                let sum = x.wide().zip(y.wide()).ok_or("number out of range")?;
                Num::Wide(
                    sum.0
                        .add(sum.1)
                        .map_err(|_| "the sum has more digits than can be kept (38 at most)")?,
                )
            }
        }
    }))
}

pub(super) fn num_value(n: Option<Num>) -> Value {
    n.map(Num::value).unwrap_or(Value::Null)
}

pub(super) fn value_num(v: &Value) -> Option<Num> {
    match v {
        Value::Int(i) => Some(Num::Int(*i)),
        Value::Float(f) => Some(Num::Float(*f)),
        // Never rounded: a sum can have more digits than a `Decimal` keeps.
        Value::Decimal(s) => Decimal::from_str_exact(s)
            .ok()
            .map(Num::Dec)
            .or_else(|| Wide::parse(s).map(Num::Wide)),
        _ => None,
    }
}

/// Puts `v` in its place unless it is there; returns the bytes added.
fn insert_sorted(list: &mut Vec<Value>, v: Value) -> usize {
    match list.binary_search_by(|x| cmp_values(x, &v)) {
        Ok(_) => 0,
        Err(at) => {
            let grown = value_size(&v);
            list.insert(at, v);
            grown
        }
    }
}

impl State {
    pub(super) fn new(f: AggFn) -> State {
        match f {
            AggFn::Sum => State::Sum(None),
            AggFn::Count | AggFn::CountRows => State::Count(0),
            AggFn::CountDistinct => State::Distinct(BTreeSet::new()),
            AggFn::Avg | AggFn::AvgHop => State::Avg(None, 0),
            AggFn::Min => State::Min(Value::Null),
            AggFn::Max => State::Max(Value::Null),
            AggFn::First | AggFn::FirstValue => State::First(None),
            AggFn::Last | AggFn::LastValue => State::Last(None),
            AggFn::Concat => State::Concat(Vec::new()),
            AggFn::ConcatDistinct => State::Sorted(Vec::new()),
            AggFn::Median | AggFn::Percentile(_) | AggFn::NearestRank(_) => {
                State::Values(Vec::new())
            }
            AggFn::StdDev | AggFn::StdDevSample | AggFn::StdDevSampleHop => {
                State::StdDev(Variance::default())
            }
        }
    }

    pub(super) fn size(&self) -> usize {
        match self {
            State::Distinct(s) => s.iter().map(|t| t.len() + 40).sum(),
            State::Concat(v) => v.iter().map(|t| t.1.len() + 40).sum(),
            State::Values(v) => v.len() * 32,
            State::Sorted(v) => v.iter().map(value_size).sum(),
            State::Min(v) | State::Max(v) => value_size(v),
            State::First(Some((_, v))) | State::Last(Some((_, v))) => value_size(v),
            _ => 0,
        }
    }

    /// Whether [`State::size`] goes through a list (then [`State::update`]
    /// tells how much it grew instead).
    pub(super) fn is_list(&self) -> bool {
        matches!(
            self,
            State::Distinct(_) | State::Concat(_) | State::Sorted(_) | State::Values(_)
        )
    }

    /// Adds one row's value (`n`: the value as a number, for sum / avg).
    /// Returns how much [`State::size`] of a list state grew.
    pub(super) fn update(
        &mut self,
        f: AggFn,
        v: &Value,
        n: Option<Num>,
        seq: i64,
    ) -> Result<usize, String> {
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
            State::Sorted(list) => {
                if !v.is_null() {
                    return Ok(insert_sorted(list, v.clone()));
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
    pub(super) fn merge(&mut self, other: State) -> Result<(), String> {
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
            (State::Sorted(a), State::Sorted(b)) => {
                for v in b {
                    insert_sorted(a, v);
                }
            }
            (State::Values(a), State::Values(b)) => a.extend(b),
            (State::StdDev(a), State::StdDev(b)) => a.merge(b),
            _ => unreachable!("same aggregate"),
        }
        Ok(())
    }

    pub(super) fn result(self, f: AggFn, separator: &str) -> Result<Value, String> {
        Ok(match self {
            State::Sum(s) => num_value(s),
            State::Count(c) => Value::Int(c),
            State::Distinct(s) => Value::Int(s.len() as i64),
            State::Avg(s, c) => match s {
                None => Value::Null,
                Some(Num::Float(f)) => Value::Float(f / c as f64),
                Some(n) => match n.dec() {
                    // Hop's mean is rounded on its own, below.
                    Some(d)
                        if divide(d, Decimal::from(c)).is_ok_and(|q| {
                            f == AggFn::AvgHop || has_the_places(q, d, Decimal::from(c))
                        }) =>
                    {
                        let mut mean =
                            divide(d, Decimal::from(c)).map_err(|e| format!("avg(): {e}"))?;
                        if f == AggFn::AvgHop {
                            mean = hop_mean(mean, d, c);
                        }
                        dec_value(mean)
                    }
                    _ => exact(n, Arith::Div, Num::Int(c)).map_err(|e| format!("avg(): {e}"))?,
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
                    return Ok(Value::Null);
                }
                list.sort_by(|a, b| cmp_values(&a.value(), &b.value()));
                let len = list.len();
                if let AggFn::NearestRank(h) = f {
                    // In whole numbers: 28% of 100 is row 28, not 29.
                    let rank = (h as u64 * len as u64).div_ceil(10000) as usize;
                    return Ok(list[rank.clamp(1, len) - 1].value());
                }
                if let AggFn::Percentile(h) = f {
                    let pos = h as f64 / 10000.0 * (len as f64 + 1.0);
                    if pos < 1.0 {
                        return Ok(Value::Float(num_as_float(list[0])));
                    }
                    if pos >= len as f64 {
                        return Ok(Value::Float(num_as_float(list[len - 1])));
                    }
                    let lo = pos.floor();
                    let (a, b) = (
                        num_as_float(list[lo as usize - 1]),
                        num_as_float(list[lo as usize]),
                    );
                    return Ok(Value::Float(a + (pos - lo) * (b - a)));
                }
                let mid = list.len() / 2;
                if list.len() % 2 == 1 {
                    return Ok(list[mid].value());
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
            State::Sorted(list) => {
                if list.is_empty() {
                    return Ok(Value::Null);
                }
                let texts: Vec<String> = list.iter().map(ToString::to_string).collect();
                Value::Text(texts.join(separator))
            }
            State::Concat(mut list) => {
                if list.is_empty() {
                    return Ok(Value::Null);
                }
                list.sort_by_key(|(s, _)| *s);
                Value::Text(
                    list.into_iter()
                        .map(|(_, t)| t)
                        .collect::<Vec<_>>()
                        .join(separator),
                )
            }
        })
    }

    /// The state as values, to write to a temporary file.
    pub(super) fn encode(&self, out: &mut Vec<Value>) {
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
            State::Sorted(list) => {
                out.push(Value::Int(list.len() as i64));
                out.extend(list.iter().cloned());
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

    pub(super) fn decode(f: AggFn, it: &mut impl Iterator<Item = Value>) -> State {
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
            AggFn::Avg | AggFn::AvgHop => {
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
            AggFn::ConcatDistinct => {
                let n = int(next());
                State::Sorted((0..n).map(|_| next()).collect())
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
