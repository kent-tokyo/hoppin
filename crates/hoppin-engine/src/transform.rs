//! Row transforms.

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_core::number::parse_number;
use hoppin_encoding::normalize::normalize_width;

/// What a transform did with a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Keep(Row),
    /// Leave the row out on purpose (a filter); counted as skipped.
    Skip,
    /// The row cannot be processed; counted as rejected and kept.
    Reject {
        row: Row,
        reason: String,
        column: Option<String>,
    },
    /// The transform keeps the row until the input ends (a sort or an
    /// aggregate); what it yields comes from [`Transform::finish`].
    Hold,
    /// Several rows for one (splitting a value into rows).
    Many(Vec<Row>),
    /// Original row and copies generated as the downstream step consumes them.
    Clones {
        row: Row,
        count: i64,
        flag: bool,
        number: bool,
    },
}

/// Generates each copy on demand, keeping only the input row between calls.
pub(crate) fn clone_rows(
    row: Row,
    count: i64,
    flag: bool,
    number: bool,
) -> impl Iterator<Item = Row> {
    (0..=count).map(move |i| {
        let mut values = row.values.clone();
        if flag {
            values.push(Value::Bool(i > 0));
        }
        if number {
            values.push(Value::Int(i));
        }
        Row {
            row: row.row,
            values,
        }
    })
}

/// Rows a transform yields after its input ended.
pub type Rows<'a> = Box<dyn Iterator<Item = Result<Row, DataError>> + 'a>;

/// A step between reader and writer.
pub trait Transform {
    /// Schema of the rows this transform yields for `input`. Called once
    /// before any row; resolve column names here and fail on unknown ones.
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError>;

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError>;

    /// Set once before execution for transforms that wait on external events.
    fn set_control(
        &mut self,
        _stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        _cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
    }

    /// Called once after the last row: the rows held back
    /// ([`Outcome::Hold`]), in order.
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(std::iter::empty()))
    }

    /// Steps with two inputs (joins, lookups): the columns of the second
    /// input, given before [`Transform::output_schema`].
    fn second_input(&mut self, _schema: &Schema) -> Result<(), DataError> {
        Ok(())
    }

    /// A row from the second input.
    fn apply_second(&mut self, _row: Row) -> Result<(), DataError> {
        Ok(())
    }

    /// The second input ended: the rows held back until then, in order.
    fn second_done(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(std::iter::empty()))
    }

    /// Changes to write when the run succeeds, together with the outputs
    /// (a dimension table's new versions). Called once after the last
    /// row; dropping the result writes nothing.
    fn pending(&mut self) -> Option<Box<dyn Commit + Send>> {
        None
    }
}

/// Work a step leaves to the end of a successful run.
pub trait Commit {
    fn commit(self: Box<Self>) -> Result<(), String>;
}

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

#[derive(Clone)]
struct DelayControl {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

fn wait_delay(millis: u64, control: &Option<DelayControl>) -> bool {
    use std::sync::atomic::Ordering;
    let stopped = || {
        control.as_ref().is_some_and(|c| {
            c.stop.load(Ordering::Relaxed)
                || c.cancel.as_ref().is_some_and(|v| v.load(Ordering::Relaxed))
        })
    };
    let mut remaining = std::time::Duration::from_millis(millis);
    while !remaining.is_zero() {
        if stopped() {
            return false;
        }
        let chunk = remaining.min(std::time::Duration::from_millis(50));
        std::thread::sleep(chunk);
        remaining = remaining.saturating_sub(chunk);
    }
    !stopped()
}

/// Delay each row before passing it downstream.
pub struct Delay {
    millis: u64,
    control: Option<DelayControl>,
}
impl Delay {
    pub fn new(millis: u64) -> Self {
        Self {
            millis,
            control: None,
        }
    }
}
impl Transform for Delay {
    fn set_control(
        &mut self,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.control = Some(DelayControl { stop, cancel });
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(if wait_delay(self.millis, &self.control) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Delay rows using timeout and scale values from optional input fields.
pub struct DynamicDelay {
    amount: u64,
    scale: u64,
    timeout_field: Option<String>,
    scale_field: Option<String>,
    timeout_index: Option<usize>,
    scale_index: Option<usize>,
    control: Option<DelayControl>,
}

impl DynamicDelay {
    pub fn new(
        amount: u64,
        scale: u64,
        timeout_field: Option<String>,
        scale_field: Option<String>,
    ) -> Self {
        Self {
            amount,
            scale,
            timeout_field,
            scale_field,
            timeout_index: None,
            scale_index: None,
            control: None,
        }
    }
}

impl Transform for DynamicDelay {
    fn set_control(
        &mut self,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) {
        self.control = Some(DelayControl { stop, cancel });
    }
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let lookup = |name: &Option<String>| {
            name.as_ref()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .transpose()
        };
        self.timeout_index = lookup(&self.timeout_field)?;
        self.scale_index = lookup(&self.scale_field)?;
        if let Some(index) = self.timeout_index
            && !matches!(
                input.fields[index].ty,
                DataType::Integer | DataType::Decimal { .. } | DataType::Float | DataType::String
            )
        {
            return Err(DataError::new(
                Location::default(),
                "delay timeout field must be numeric or text",
            ));
        }
        if let Some(index) = self.scale_index
            && input.fields[index].ty != DataType::String
        {
            return Err(DataError::new(
                Location::default(),
                "delay scale field must be text",
            ));
        }
        Ok(input.clone())
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let error = |message: &str| DataError::new(Location::default(), message);
        let amount = match self.timeout_index.map(|i| &row.values[i]) {
            None => self.amount,
            Some(Value::Null) => 0,
            Some(Value::Int(n)) if *n >= 0 => *n as u64,
            Some(Value::Text(s)) if s.is_empty() => 0,
            Some(value) => {
                let number = match value {
                    Value::Float(n) => Some(*n),
                    Value::Decimal(s) | Value::Text(s) => s.trim().parse::<f64>().ok(),
                    _ => None,
                }
                .ok_or_else(|| error("invalid delay timeout field"))?;
                if number.is_nan() {
                    // Java Math.round(NaN) returns zero in Hop.
                    0
                } else {
                    let rounded = (number + 0.5).floor();
                    if !rounded.is_finite() || rounded < 0.0 || rounded >= i64::MAX as f64 {
                        return Err(error("delay timeout field out of range"));
                    }
                    rounded as u64
                }
            }
        };
        let scale = match self.scale_index.map(|i| &row.values[i]) {
            None => self.scale,
            Some(Value::Null) => 1000,
            Some(Value::Text(s)) if s.is_empty() => 1000,
            Some(Value::Text(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "ms" | "msec" | "millisecond" | "milliseconds" => 1,
                "s" | "sec" | "secs" | "second" | "seconds" => 1000,
                "m" | "min" | "mins" | "minute" | "minutes" => 60000,
                "h" | "hr" | "hour" | "hours" => 3600000,
                _ => return Err(error("invalid delay scale field")),
            },
            _ => return Err(error("delay scale field must be text")),
        };
        let millis = amount
            .checked_mul(scale)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or_else(|| error("delay is too large"))?;
        Ok(if wait_delay(millis, &self.control) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

pub struct Select {
    names: Vec<String>,
    keep_unspecified: bool,
    indices: Vec<usize>,
    /// No column is selected twice, so values can be moved.
    distinct: bool,
}

impl Select {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Select {
        Select {
            keep_unspecified: false,
            names: names.into_iter().map(Into::into).collect(),
            indices: Vec::new(),
            distinct: false,
        }
    }
}

impl Select {
    pub(crate) fn keeping_unspecified(mut self, keep: bool) -> Self {
        self.keep_unspecified = keep;
        self
    }
}

impl Transform for Select {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = self
            .names
            .iter()
            .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
            .collect::<Result<_, _>>()?;
        if self.keep_unspecified {
            for index in 0..input.fields.len() {
                if !self.indices.contains(&index) {
                    self.indices.push(index);
                }
            }
        }
        let mut sorted = self.indices.clone();
        sorted.sort_unstable();
        self.distinct = sorted.windows(2).all(|w| w[0] != w[1]);
        Ok(Schema::new(
            self.indices
                .iter()
                .map(|&i| input.fields[i].clone())
                .collect(),
        ))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let values = if self.distinct {
            self.indices
                .iter()
                .map(|&i| std::mem::replace(&mut row.values[i], Value::Null))
                .collect()
        } else {
            self.indices
                .iter()
                .map(|&i| row.values[i].clone())
                .collect()
        };
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}

/// Apache Hop CSV field names, matching headers first and remaining fields
/// by position. Missing declared fields are NULL; extra input fields drop.
pub struct CsvFields {
    names: Vec<String>,
    header: bool,
    sources: Vec<Option<usize>>,
}

impl CsvFields {
    pub fn new(names: Vec<String>, header: bool) -> Self {
        Self {
            names,
            header,
            sources: Vec::new(),
        }
    }
}

impl Transform for CsvFields {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.sources = vec![None; self.names.len()];
        if self.header {
            let mut unmatched = Vec::new();
            for (source, field) in input.fields.iter().enumerate() {
                if let Some(target) = self
                    .names
                    .iter()
                    .enumerate()
                    .position(|(i, name)| name == &field.name && self.sources[i].is_none())
                {
                    self.sources[target] = Some(source);
                } else {
                    unmatched.push(source);
                }
            }
            let mut rest = unmatched.into_iter();
            for slot in &mut self.sources {
                if slot.is_none() {
                    *slot = rest.next();
                }
            }
        } else {
            for (i, slot) in self.sources.iter_mut().enumerate() {
                if i < input.len() {
                    *slot = Some(i);
                }
            }
        }
        Ok(Schema::new(
            self.names
                .iter()
                .map(|name| Field::new(name, DataType::String))
                .collect(),
        ))
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        // Each source fills one field (see `output_schema`), so its value
        // can be moved.
        Ok(Outcome::Keep(Row {
            row: row.row,
            values: self
                .sources
                .iter()
                .map(|i| {
                    i.and_then(|i| row.values.get_mut(i))
                        .map_or(Value::Null, |v| std::mem::replace(v, Value::Null))
                })
                .collect(),
        }))
    }
}

/// Renames columns: `(old, new)` pairs.
pub struct Rename {
    pairs: Vec<(String, String)>,
}

impl Rename {
    pub fn new<A: Into<String>, B: Into<String>>(
        pairs: impl IntoIterator<Item = (A, B)>,
    ) -> Rename {
        Rename {
            pairs: pairs
                .into_iter()
                .map(|(a, b)| (a.into(), b.into()))
                .collect(),
        }
    }
}

impl Transform for Rename {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        for (old, new) in &self.pairs {
            let i = input.index_of(old).ok_or_else(|| missing(old, input))?;
            out.fields[i].name = new.clone();
        }
        Ok(out)
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(Outcome::Keep(row))
    }
}

/// Appends a column with the same value in every row, e.g. the period
/// column (`年月 = 202611`) for a monthly replace.
pub struct AddConstant {
    name: String,
    value: Value,
}

impl AddConstant {
    pub fn new(name: impl Into<String>, value: Value) -> AddConstant {
        AddConstant {
            name: name.into(),
            value,
        }
    }
}

impl Transform for AddConstant {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if input.index_of(&self.name).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!("column `{}` already exists", self.name),
            ));
        }
        let mut out = input.clone();
        let ty = self.value.data_type().unwrap_or(DataType::String);
        out.fields.push(Field {
            name: self.name.clone(),
            ty,
            nullable: self.value.is_null(),
        });
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        row.values.push(self.value.clone());
        Ok(Outcome::Keep(row))
    }
}

/// Keeps rows for which the predicate is true; others are skipped.
pub struct Filter<F> {
    predicate: F,
}

impl<F: FnMut(&Row) -> bool> Filter<F> {
    pub fn new(predicate: F) -> Filter<F> {
        Filter { predicate }
    }
}

impl<F: FnMut(&Row) -> bool> Transform for Filter<F> {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(if (self.predicate)(&row) {
            Outcome::Keep(row)
        } else {
            Outcome::Skip
        })
    }
}

/// Full-width ASCII → half-width, half-width katakana → full-width, in
/// every text value (or only the named columns).
pub struct NormalizeWidth {
    names: Option<Vec<String>>,
    indices: Vec<usize>,
}

impl NormalizeWidth {
    pub fn all() -> NormalizeWidth {
        NormalizeWidth {
            names: None,
            indices: Vec::new(),
        }
    }

    pub fn columns<S: Into<String>>(names: impl IntoIterator<Item = S>) -> NormalizeWidth {
        NormalizeWidth {
            names: Some(names.into_iter().map(Into::into).collect()),
            indices: Vec::new(),
        }
    }
}

impl Transform for NormalizeWidth {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.indices = match &self.names {
            None => (0..input.len()).collect(),
            Some(names) => names
                .iter()
                .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
                .collect::<Result<_, _>>()?,
        };
        Ok(input.clone())
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for &i in &self.indices {
            if let Value::Text(s) = &row.values[i]
                && let std::borrow::Cow::Owned(n) = normalize_width(s)
            {
                row.values[i] = Value::Text(n);
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// Converts text values to typed values. A value that does not fit the
/// target type rejects the row (naming the column); nothing is rounded,
/// truncated or guessed.
pub struct Cast {
    targets: Vec<(String, DataType)>,
    resolved: Vec<(usize, DataType, String)>,
}

impl Cast {
    pub fn new<S: Into<String>>(targets: impl IntoIterator<Item = (S, DataType)>) -> Cast {
        Cast {
            targets: targets.into_iter().map(|(n, t)| (n.into(), t)).collect(),
            resolved: Vec::new(),
        }
    }
}

impl Transform for Cast {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        self.resolved.clear();
        for (name, ty) in &self.targets {
            let i = input.index_of(name).ok_or_else(|| missing(name, input))?;
            out.fields[i].ty = *ty;
            self.resolved.push((i, *ty, name.clone()));
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (i, ty, name) in &self.resolved {
            match cast(&row.values[*i], *ty) {
                Ok(v) => row.values[*i] = v,
                Err(reason) => {
                    let column = Some(name.clone());
                    return Ok(Outcome::Reject {
                        row,
                        reason,
                        column,
                    });
                }
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// A number in scientific notation (`1e3`, `-1.5E+05`, `2.5e-3`), as
/// databases, JSON and Excel exports write large or small floats, as
/// plain decimal text (`1000`, `-150000`, `0.0025`), exactly. `None` for
/// anything else. Only for explicit conversions (`cast`, `to_number`):
/// type detection keeps such values as text, so codes like `1E3` stay
/// codes.
pub fn parse_scientific(s: &str) -> Option<String> {
    let t = s.trim();
    let (mantissa, exp) = t.split_once(['e', 'E'])?;
    let m = mantissa.strip_prefix(['-', '+']).unwrap_or(mantissa);
    let (int, frac) = m.split_once('.').unwrap_or((m, ""));
    let e = exp.strip_prefix(['-', '+']).unwrap_or(exp);
    let digits = |x: &str| x.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || !digits(int) || !digits(frac) || e.is_empty() || !digits(e) {
        return None;
    }
    let d = rust_decimal::Decimal::from_scientific(t).ok()?;
    Some(d.normalize().to_string())
}

/// Converts one value. NULL stays NULL.
pub fn cast(v: &Value, ty: DataType) -> Result<Value, String> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let text = v.to_string();
    let t = text.trim();
    let fail = || format!("`{text}` is not a valid {ty}");
    Ok(match ty {
        DataType::String => Value::Text(text.clone()),
        // Y / N as Apache Hop writes booleans.
        DataType::Boolean => match t {
            "true" | "TRUE" | "True" | "1" | "Y" | "y" => Value::Bool(true),
            "false" | "FALSE" | "False" | "0" | "N" | "n" => Value::Bool(false),
            _ => return Err(fail()),
        },
        DataType::Integer => match v {
            Value::Int(i) => Value::Int(*i),
            _ => {
                let n = parse_number(t)
                    .or_else(|| parse_scientific(t))
                    .ok_or_else(fail)?;
                Value::Int(n.parse().map_err(|_| fail())?)
            }
        },
        DataType::Decimal { precision, scale } => {
            // Business formats (1,234 / (1,234) / ▲1,234 / ¥1,234) are exact.
            let n = parse_number(t)
                .or_else(|| parse_scientific(t))
                .ok_or_else(fail)?;
            let Some(Value::Decimal(d)) = Value::decimal(&n) else {
                return Err(fail());
            };
            let digits = d.trim_start_matches('-');
            let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
            let int_digits = int.trim_start_matches('0').len();
            if frac.len() > scale as usize {
                return Err(format!(
                    "`{text}` has {} digits after the point, more than {ty} allows (no rounding)",
                    frac.len()
                ));
            }
            if int_digits > (precision - scale) as usize {
                return Err(format!("`{text}` is too large for {ty}"));
            }
            Value::Decimal(d)
        }
        DataType::Float => Value::Float(t.parse().map_err(|_| fail())?),
        DataType::Date => match v {
            Value::Date(d) => Value::Date(*d),
            _ => Value::Date(parse_date(t).ok_or_else(fail)?),
        },
        DataType::Timestamp => match v {
            Value::Timestamp(ts) => Value::Timestamp(*ts),
            _ => match parse_timestamp(t) {
                Some(ts) => Value::Timestamp(ts),
                None => {
                    let date = parse_date(t).ok_or_else(fail)?;
                    Value::Timestamp(hoppin_core::date::Timestamp {
                        date,
                        hour: 0,
                        minute: 0,
                        second: 0,
                        nanos: 0,
                    })
                }
            },
        },
    })
}

/// Drops the named columns.
pub struct Remove {
    names: Vec<String>,
    keep: Vec<usize>,
}

impl Remove {
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Remove {
        Remove {
            names: names.into_iter().map(Into::into).collect(),
            keep: Vec::new(),
        }
    }
}

impl Transform for Remove {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut drop = Vec::new();
        for n in &self.names {
            drop.push(input.index_of(n).ok_or_else(|| missing(n, input))?);
        }
        self.keep = (0..input.len()).filter(|i| !drop.contains(i)).collect();
        Ok(Schema::new(
            self.keep.iter().map(|&i| input.fields[i].clone()).collect(),
        ))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let mut values: Vec<Option<Value>> = row.values.into_iter().map(Some).collect();
        let values = self
            .keep
            .iter()
            .map(|&i| {
                values
                    .get_mut(i)
                    .and_then(Option::take)
                    .unwrap_or(Value::Null)
            })
            .collect();
        Ok(Outcome::Keep(Row {
            row: row.row,
            values,
        }))
    }
}

/// Keeps rows matching a condition ([`crate::expr`]); others are skipped.
/// A row the condition cannot be checked on (a number compared with text)
/// is rejected with the reason.
pub struct Where {
    expr: crate::expr::Expr,
}

impl Where {
    pub fn new(condition: &str) -> Result<Where, String> {
        Ok(Where {
            expr: crate::expr::parse(condition)?,
        })
    }
}

impl Transform for Where {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.expr
            .resolve(input)
            .map_err(|e| DataError::new(Location::default(), e))?;
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(match self.expr.eval(&row.values) {
            Ok(true) => Outcome::Keep(row),
            Ok(false) => Outcome::Skip,
            Err(reason) => Outcome::Reject {
                row,
                // The condition's messages start with the column they are about.
                column: reason
                    .strip_prefix("column `")
                    .and_then(|r| r.split_once('`'))
                    .map(|(c, _)| c.to_string()),
                reason,
            },
        })
    }
}

/// Sets columns from expressions ([`crate::expr`]): an existing column is
/// replaced, a new one is added at the end. Later expressions can use
/// columns set by earlier ones.
pub struct Calc {
    columns: Vec<(String, String)>,
    exprs: Vec<(Option<usize>, crate::expr::Expr, DataType, String)>,
}

impl Calc {
    /// `(column, expression)` pairs; checks the expressions' syntax.
    pub fn new(columns: Vec<(String, String)>) -> Result<Calc, String> {
        for (c, e) in &columns {
            crate::expr::parse(e).map_err(|err| format!("column `{c}`: {err}"))?;
        }
        Ok(Calc {
            columns,
            exprs: Vec::new(),
        })
    }
}

impl Transform for Calc {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut out = input.clone();
        self.exprs.clear();
        for (name, text) in &self.columns {
            let mut e = crate::expr::parse(text).map_err(|err| {
                DataError::new(Location::default(), format!("column `{name}`: {err}"))
            })?;
            e.resolve(&out).map_err(|err| {
                DataError::new(Location::default(), format!("column `{name}`: {err}"))
            })?;
            let ty = e.data_type();
            let at = out.index_of(name);
            match at {
                Some(i) => {
                    out.fields[i].ty = ty;
                    out.fields[i].nullable = true;
                }
                None => out.fields.push(Field {
                    name: name.clone(),
                    ty,
                    nullable: true,
                }),
            }
            self.exprs.push((at, e, ty, name.clone()));
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (at, e, ty, name) in &self.exprs {
            let v = match e.value(&row.values) {
                Ok(v) => crate::expr::conform_into(v.into_owned(), *ty),
                Err(reason) => {
                    let column = reason
                        .split_once("column `")
                        .and_then(|(_, r)| r.split_once('`'))
                        .map(|(c, _)| c.to_string())
                        .unwrap_or_else(|| name.clone());
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("{name}: {reason}"),
                        column: Some(column),
                    });
                }
            };
            match at {
                Some(i) => row.values[*i] = v,
                None => row.values.push(v),
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// Replaces values by a table (Hop's Value Mapper): `"A" → "法人"`. The
/// key `""` matches NULL and empty text.
pub struct MapValues {
    column: String,
    to: Option<String>,
    values: std::collections::HashMap<String, String>,
    default: Option<String>,
    source: usize,
    target: Option<usize>,
}

impl MapValues {
    pub fn new(
        column: String,
        to: Option<String>,
        values: Vec<(String, String)>,
        default: Option<String>,
    ) -> MapValues {
        MapValues {
            column,
            to,
            values: values.into_iter().collect(),
            default,
            source: 0,
            target: None,
        }
    }
}

impl Transform for MapValues {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.source = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut out = input.clone();
        match &self.to {
            None => {
                out.fields[self.source].ty = DataType::String;
                self.target = Some(self.source);
            }
            Some(to) => {
                if let Some(i) = input.index_of(to) {
                    out.fields[i].ty = DataType::String;
                    self.target = Some(i);
                } else {
                    out.fields.push(Field {
                        name: to.clone(),
                        ty: DataType::String,
                        nullable: true,
                    });
                    self.target = None;
                }
            }
        }
        Ok(out)
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let v = &row.values[self.source];
        let key = v.to_string();
        let new = match self.values.get(&key) {
            Some(m) if m.is_empty() && key.is_empty() => Value::Null,
            Some(m) => Value::Text(m.clone()),
            None => match &self.default {
                Some(d) if !v.is_null() => Value::Text(d.clone()),
                _ if self.to.is_none() => Value::Text(key).pipe_null(v),
                _ => Value::Null,
            },
        };
        match self.target {
            Some(i) => row.values[i] = new,
            None => row.values.push(new),
        }
        Ok(Outcome::Keep(row))
    }
}

trait PipeNull {
    fn pipe_null(self, original: &Value) -> Value;
}

impl PipeNull for Value {
    /// NULL when the original was NULL.
    fn pipe_null(self, original: &Value) -> Value {
        if original.is_null() {
            Value::Null
        } else {
            self
        }
    }
}

/// Replaces NULL (and, for text columns, empty text) with a value given as
/// text and converted to each column's type.
pub struct IfNull {
    columns: Vec<(String, String)>,
    all: Option<String>,
    resolved: Vec<(usize, Value, bool)>,
}

impl IfNull {
    pub fn new(columns: Vec<(String, String)>, all: Option<String>) -> IfNull {
        IfNull {
            columns,
            all,
            resolved: Vec::new(),
        }
    }
}

impl Transform for IfNull {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.resolved.clear();
        let mut targets: Vec<(usize, &str)> = Vec::new();
        for (c, v) in &self.columns {
            let i = input.index_of(c).ok_or_else(|| missing(c, input))?;
            targets.push((i, v));
        }
        if let Some(all) = &self.all {
            for i in 0..input.len() {
                if !targets.iter().any(|(j, _)| *j == i) {
                    targets.push((i, all));
                }
            }
        }
        for (i, text) in targets {
            let f = &input.fields[i];
            let v = cast(&Value::Text(text.to_string()), f.ty).map_err(|e| {
                DataError::new(
                    Location::default(),
                    format!("column `{}` is {}: the value for NULL {e}", f.name, f.ty),
                )
            })?;
            self.resolved.push((i, v, f.ty == DataType::String));
        }
        Ok(input.clone())
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (i, v, text) in &self.resolved {
            let empty = match &row.values[*i] {
                Value::Null => true,
                Value::Text(s) => *text && s.is_empty(),
                _ => false,
            };
            if empty {
                row.values[*i] = v.clone();
            }
        }
        Ok(Outcome::Keep(row))
    }
}

/// Checks the column of a `switch` step and leaves out the rows that no
/// case (and no default) takes; the graph sends the others on by
/// [`Switch::route`].
pub struct Switch {
    column: String,
    cases: Vec<(String, String)>,
    has_default: bool,
    contains: bool,
    index: usize,
    /// Case key (or text for `contains`), target.
    keys: Vec<(String, String)>,
}

impl Switch {
    pub fn new(
        column: String,
        cases: Vec<(String, String)>,
        has_default: bool,
        contains: bool,
    ) -> Switch {
        Switch {
            column,
            cases,
            has_default,
            contains,
            index: 0,
            keys: Vec::new(),
        }
    }

    /// The target for `row`: the first case that matches, `None` for the
    /// default.
    pub fn route(&self, row: &Row) -> Option<&str> {
        let v = &row.values[self.index];
        let empty = matches!(v, Value::Null) || matches!(v, Value::Text(t) if t.is_empty());
        if self.contains {
            let text = v.to_string();
            return self
                .keys
                .iter()
                .find(|(k, _)| {
                    if k.is_empty() {
                        empty
                    } else {
                        !empty && text.contains(k.as_str())
                    }
                })
                .map(|(_, t)| t.as_str());
        }
        let key = if empty {
            String::new()
        } else {
            crate::blocking::key_text(&[v])
        };
        self.keys
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, t)| t.as_str())
    }
}

impl Transform for Switch {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let ty = input.fields[self.index].ty;
        self.keys.clear();
        for (value, target) in &self.cases {
            let key = if value.is_empty() || self.contains {
                value.clone()
            } else {
                let v = cast(&Value::Text(value.clone()), ty).map_err(|e| {
                    DataError::new(
                        Location::default(),
                        format!("column `{}` is {ty}: the case value {e}", self.column),
                    )
                })?;
                crate::blocking::key_text(&[&v])
            };
            self.keys.push((key, target.clone()));
        }
        Ok(input.clone())
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        if !self.has_default && self.route(&row).is_none() {
            return Ok(Outcome::Skip);
        }
        Ok(Outcome::Keep(row))
    }
}

/// Adds a column with 1, 2, 3, ... (`start`, `increment`). With `max`,
/// the next number after it starts over at `start`. With `reset`, the
/// count starts over whenever those columns change from the row before
/// (as Apache Hop's "add value fields changing sequence").
pub struct Sequence {
    column: String,
    start: i64,
    increment: i64,
    max: Option<i64>,
    reset: Vec<String>,
    reset_idx: Vec<usize>,
    next: i64,
    last: Option<Vec<Value>>,
}

impl Sequence {
    pub fn new(
        column: String,
        start: i64,
        increment: i64,
        max: Option<i64>,
        reset: Vec<String>,
    ) -> Sequence {
        Sequence {
            column,
            start,
            increment,
            max,
            reset,
            reset_idx: Vec::new(),
            next: start,
            last: None,
        }
    }
}

impl Transform for Sequence {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if input.index_of(&self.column).is_some() {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; give the sequence another name",
                    self.column
                ),
            ));
        }
        self.reset_idx = self
            .reset
            .iter()
            .map(|n| input.index_of(n).ok_or_else(|| missing(n, input)))
            .collect::<Result<_, _>>()?;
        let mut fields = input.fields.clone();
        fields.push(Field::new(self.column.clone(), DataType::Integer));
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        if !self.reset_idx.is_empty() {
            let now: Vec<Value> = self
                .reset_idx
                .iter()
                .map(|&i| row.values[i].clone())
                .collect();
            if self.last.as_ref().is_some_and(|l| *l != now) {
                self.next = self.start;
            }
            self.last = Some(now);
        }
        let v = self.next;
        let mut n = v.saturating_add(self.increment);
        if let Some(max) = self.max {
            let over = if self.increment > 0 { n > max } else { n < max };
            if over {
                n = self.start;
            }
        }
        self.next = n;
        row.values.push(Value::Int(v));
        Ok(Outcome::Keep(row))
    }
}

/// How a value is cut: at a separator text, or at matches of a regular
/// expression.
pub enum Separator {
    Text(String),
    Pattern(regex::Regex),
    /// Text with parts that may be enclosed in a character (`"a, b",c`).
    Enclosed(String, char),
}

impl Separator {
    fn split<'a>(&'a self, s: &'a str) -> Vec<std::borrow::Cow<'a, str>> {
        use std::borrow::Cow;
        match self {
            Separator::Text(t) => s.split(t.as_str()).map(Cow::Borrowed).collect(),
            Separator::Pattern(p) => p.split(s).map(Cow::Borrowed).collect(),
            Separator::Enclosed(sep, q) => split_enclosed(s, sep, *q)
                .into_iter()
                .map(Cow::Owned)
                .collect(),
        }
    }
}

/// Splits `s` at `sep` outside the enclosure `q`; enclosures are removed
/// and `qq` inside one is a single `q` (as Hop's Split field to rows).
fn split_enclosed(s: &str, sep: &str, q: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut inside = false;
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == q {
            let after = &rest[c.len_utf8()..];
            if inside && after.starts_with(q) {
                cur.push(q);
                rest = &after[q.len_utf8()..];
            } else {
                inside = !inside;
                rest = after;
            }
            continue;
        }
        if !inside && !sep.is_empty() && rest.starts_with(sep) {
            parts.push(std::mem::take(&mut cur));
            rest = &rest[sep.len()..];
            continue;
        }
        cur.push(c);
        rest = &rest[c.len_utf8()..];
    }
    parts.push(cur);
    parts
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Text(t) => Some(t.clone()),
        other => Some(other.to_string()),
    }
}

/// Splits a column into several text columns (`東京都 千代田区` → `都道府県`,
/// `市区町村`), in the column's place; missing parts are empty, extra parts
/// are left out. With `keep`, the column stays and the new ones follow it.
pub struct Split {
    column: String,
    separator: Separator,
    into: Vec<String>,
    keep: bool,
    append: bool,
    index: usize,
}

impl Split {
    pub fn new(column: String, separator: Separator, into: Vec<String>, keep: bool) -> Split {
        Split {
            column,
            separator,
            into,
            keep,
            append: false,
            index: 0,
        }
    }

    pub fn append_kept(mut self, append: bool) -> Self {
        self.append = append;
        self
    }
}

impl Transform for Split {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut fields = input.fields.clone();
        let at = if self.keep {
            if self.append {
                fields.len()
            } else {
                self.index + 1
            }
        } else {
            fields.remove(self.index);
            self.index
        };
        for (k, n) in self.into.iter().enumerate() {
            if fields.iter().any(|f| f.name == *n) {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{n}`; split into other names"),
                ));
            }
            fields.insert(at + k, Field::new(n.clone(), DataType::String));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let text = text_of(&row.values[self.index]);
        let mut parts: Vec<Value> = match &text {
            Some(t) => self
                .separator
                .split(t)
                .into_iter()
                .take(self.into.len())
                .map(|p| Value::Text(p.to_string()))
                .collect(),
            None => Vec::new(),
        };
        parts.resize(self.into.len(), Value::Null);
        let at = if self.keep {
            if self.append {
                row.values.len()
            } else {
                self.index + 1
            }
        } else {
            row.values.remove(self.index);
            self.index
        };
        row.values.splice(at..at, parts);
        Ok(Outcome::Keep(row))
    }
}

/// Adds a marker to the last input row, keeping at most one row in memory.
pub struct DetectLastRow {
    column: Option<String>,
    pending: Option<Row>,
}

impl DetectLastRow {
    pub fn new(column: Option<String>) -> Self {
        Self {
            column,
            pending: None,
        }
    }

    fn mark(&self, mut row: Row, last: bool) -> Row {
        if self.column.is_some() {
            row.values.push(Value::Bool(last));
        }
        row
    }
}

impl Transform for DetectLastRow {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let mut fields = input.fields.clone();
        if let Some(name) = &self.column {
            if input.index_of(name).is_some() {
                return Err(DataError::new(
                    Location::default(),
                    format!("the rows already have a column `{name}`"),
                ));
            }
            fields.push(Field::new(name.clone(), DataType::Boolean));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        Ok(match self.pending.replace(row) {
            Some(previous) => Outcome::Keep(self.mark(previous, false)),
            None => Outcome::Hold,
        })
    }

    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let row = self.pending.take().map(|row| self.mark(row, true));
        Ok(Box::new(row.into_iter().map(Ok)))
    }
}

/// Checks local filesystem paths supplied in an input column.
pub struct FileExists {
    column: String,
    result: String,
    file_type: Option<String>,
    base_dir: std::path::PathBuf,
    index: Option<usize>,
}

impl FileExists {
    pub fn new(
        column: String,
        result: String,
        file_type: Option<String>,
        base_dir: std::path::PathBuf,
    ) -> Self {
        Self {
            column,
            result,
            file_type,
            base_dir,
            index: None,
        }
    }
}

impl Transform for FileExists {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = Some(
            input
                .index_of(&self.column)
                .ok_or_else(|| missing(&self.column, input))?,
        );
        let mut fields = input.fields.clone();
        fields.push(Field::new(self.result.clone(), DataType::Boolean));
        if let Some(name) = &self.file_type {
            fields.push(Field::new(name.clone(), DataType::String));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(field) = fields
            .iter()
            .find(|field| !seen.insert(field.name.as_str()))
        {
            return Err(DataError::new(
                Location::default(),
                format!("the rows already have a column `{}`", field.name),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        let value = &row.values[self.index.expect("schema initialized")];
        let filename = match value {
            Value::Null => String::new(),
            Value::Text(text) => text.clone(),
            _ => {
                return Ok(Outcome::Reject {
                    row,
                    reason: "file-exists requires a text path".into(),
                    column: Some(self.column.clone()),
                });
            }
        };
        let scheme = filename.split_once(':').is_some_and(|(prefix, _)| {
            !prefix.is_empty()
                && prefix.as_bytes()[0].is_ascii_alphabetic()
                && prefix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
                && !(cfg!(windows) && prefix.len() == 1)
        });
        if scheme || filename.contains("${") {
            return Ok(Outcome::Reject {
                row,
                reason: "file-exists supports local paths without unresolved variables".into(),
                column: Some(self.column.clone()),
            });
        }
        let metadata = if filename.is_empty() {
            None
        } else {
            let path = crate::definition::resolve_path(&filename, &self.base_dir);
            match std::fs::metadata(path) {
                Ok(metadata) => Some(metadata),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    return Ok(Outcome::Reject {
                        row,
                        reason: format!("cannot check path: {e}"),
                        column: Some(self.column.clone()),
                    });
                }
            }
        };
        if self.file_type.is_some()
            && metadata
                .as_ref()
                .is_some_and(|m| !m.is_file() && !m.is_dir())
        {
            return Ok(Outcome::Reject {
                row,
                reason: "file-exists cannot identify this filesystem object type".into(),
                column: Some(self.column.clone()),
            });
        }
        row.values.push(Value::Bool(metadata.is_some()));
        if self.file_type.is_some() {
            row.values.push(match metadata {
                Some(m) if m.is_file() => Value::Text("file".into()),
                Some(m) if m.is_dir() => Value::Text("folder".into()),
                _ => Value::Null,
            });
        }
        Ok(Outcome::Keep(row))
    }
}

/// Emits the input row followed by the requested number of copies.
pub struct CloneRows {
    count: i64,
    count_column: Option<String>,
    index: Option<usize>,
    flag: Option<String>,
    number: Option<String>,
}

impl CloneRows {
    pub fn new(
        count: i64,
        count_column: Option<String>,
        flag: Option<String>,
        number: Option<String>,
    ) -> Self {
        Self {
            count,
            count_column,
            index: None,
            flag,
            number,
        }
    }
}

impl Transform for CloneRows {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = self
            .count_column
            .as_ref()
            .map(|name| input.index_of(name).ok_or_else(|| missing(name, input)))
            .transpose()?;
        let mut fields = input.fields.clone();
        if let Some(name) = &self.flag {
            fields.push(Field::new(name.clone(), DataType::Boolean));
        }
        if let Some(name) = &self.number {
            fields.push(Field::new(name.clone(), DataType::Integer));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(duplicate) = fields
            .iter()
            .find(|field| !seen.insert(field.name.as_str()))
        {
            return Err(DataError::new(
                Location::default(),
                format!("the rows already have a column `{}`", duplicate.name),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let count = if let Some(index) = self.index {
            let value = &row.values[index];
            let parsed = match value {
                Value::Int(n) => Some(*n),
                Value::Text(s) => s.trim().parse::<i64>().ok(),
                Value::Decimal(s) => s
                    .trim()
                    .split('.')
                    .next()
                    .and_then(|v| v.parse::<i64>().ok()),
                Value::Float(n) => Some((n + 0.5).floor() as i64),
                Value::Bool(b) => Some(i64::from(*b)),
                _ => None,
            };
            let Some(count) = parsed else {
                return Ok(Outcome::Reject {
                    row,
                    reason: "clone count must be a non-null integer".into(),
                    column: self.count_column.clone(),
                });
            };
            count
        } else {
            self.count
        };
        Ok(Outcome::Clones {
            row,
            count: count.max(0),
            flag: self.flag.is_some(),
            number: self.number.is_some(),
        })
    }
}

/// One row per part of a column (`A;B;C` → three rows). The part goes to
/// `to` (a new column at the end) or replaces the column; `number` adds the
/// part's position (1, 2, ...). An empty value gives one row with an empty
/// part.
pub struct SplitRows {
    column: String,
    separator: Separator,
    to: Option<String>,
    number: Option<String>,
    index: usize,
}

impl SplitRows {
    pub fn new(
        column: String,
        separator: Separator,
        to: Option<String>,
        number: Option<String>,
    ) -> SplitRows {
        SplitRows {
            column,
            separator,
            to,
            number,
            index: 0,
        }
    }
}

impl Transform for SplitRows {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input
            .index_of(&self.column)
            .ok_or_else(|| missing(&self.column, input))?;
        let mut fields = input.fields.clone();
        match &self.to {
            Some(n) => fields.push(Field::new(n.clone(), DataType::String)),
            None => fields[self.index].ty = DataType::String,
        }
        if let Some(n) = &self.number {
            fields.push(Field::new(n.clone(), DataType::Integer));
        }
        let mut seen = std::collections::HashSet::new();
        if let Some(dup) = fields.iter().find(|f| !seen.insert(f.name.as_str())) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "the rows already have a column `{}`; use another name",
                    dup.name
                ),
            ));
        }
        Ok(Schema::new(fields))
    }

    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        let text = text_of(&row.values[self.index]);
        let parts: Vec<Value> = match &text {
            Some(t) => self
                .separator
                .split(t)
                .into_iter()
                .map(|p| Value::Text(p.into_owned()))
                .collect(),
            None => vec![Value::Null],
        };
        let rows = parts
            .into_iter()
            .enumerate()
            .map(|(k, part)| {
                let mut values = row.values.clone();
                match &self.to {
                    Some(_) => values.push(part),
                    None => values[self.index] = part,
                }
                if self.number.is_some() {
                    values.push(Value::Int(k as i64 + 1));
                }
                Row {
                    row: row.row,
                    values,
                }
            })
            .collect();
        Ok(Outcome::Many(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_exists_rejects_nonlocal_and_unresolved_paths() {
        let schema = Schema::new(vec![Field::new("path", DataType::String)]);
        let mut step = FileExists::new(
            "path".into(),
            "exists".into(),
            Some("kind".into()),
            std::env::temp_dir(),
        );
        let output = step.output_schema(&schema).unwrap();
        assert_eq!(
            output.names().collect::<Vec<_>>(),
            ["path", "exists", "kind"]
        );
        for value in ["sftp://host/file", "zip:file.zip!/item", "${UNKNOWN}/file"] {
            let row = Row {
                row: 1,
                values: vec![Value::Text(value.into())],
            };
            assert!(
                matches!(step.apply(row).unwrap(), Outcome::Reject { .. }),
                "{value}"
            );
        }
        assert!(matches!(
            step.apply(Row {
                row: 1,
                values: vec![Value::Int(12)]
            })
            .unwrap(),
            Outcome::Reject { .. }
        ));
        let null = Row {
            row: 2,
            values: vec![Value::Null],
        };
        assert_eq!(
            step.apply(null).unwrap(),
            Outcome::Keep(Row {
                row: 2,
                values: vec![Value::Null, Value::Bool(false), Value::Null]
            })
        );
        let mut duplicate =
            FileExists::new("path".into(), "path".into(), None, std::env::temp_dir());
        assert!(duplicate.output_schema(&schema).is_err());
    }

    #[test]
    fn csv_fields_match_headers_then_remaining_positions() {
        let schema = Schema::new(
            ["other", "code", "extra", "city"]
                .into_iter()
                .map(|n| Field::new(n, DataType::String))
                .collect(),
        );
        let mut t = CsvFields::new(
            vec![
                "city".into(),
                "code".into(),
                "fallback".into(),
                "missing".into(),
            ],
            true,
        );
        let output = t.output_schema(&schema).unwrap();
        assert_eq!(
            output.names().collect::<Vec<_>>(),
            ["city", "code", "fallback", "missing"]
        );
        let row = Row {
            row: 1,
            values: ["x", "12", "y", "Tokyo"]
                .into_iter()
                .map(|v| Value::Text(v.into()))
                .collect(),
        };
        assert_eq!(
            t.apply(row).unwrap(),
            Outcome::Keep(Row {
                row: 1,
                values: ["Tokyo", "12", "x", "y"]
                    .into_iter()
                    .map(|v| Value::Text(v.into()))
                    .collect()
            })
        );
        let mut positional = CsvFields::new(vec!["a".into(), "b".into(), "c".into()], false);
        positional
            .output_schema(&Schema::new(vec![Field::new("x", DataType::String)]))
            .unwrap();
        assert_eq!(
            positional
                .apply(Row {
                    row: 1,
                    values: vec![Value::Text("v".into())]
                })
                .unwrap(),
            Outcome::Keep(Row {
                row: 1,
                values: vec![Value::Text("v".into()), Value::Null, Value::Null]
            })
        );
    }

    #[test]
    fn split_with_enclosure() {
        assert_eq!(
            split_enclosed(r#"hi,"hello, world","hey""#, ",", '"'),
            ["hi", "hello, world", "hey"]
        );
        assert_eq!(
            split_enclosed(r#""say ""hi""";x"#, ";", '"'),
            [r#"say "hi""#, "x"]
        );
        assert_eq!(split_enclosed("a||b", "||", '\''), ["a", "b"]);
        assert_eq!(split_enclosed("", ",", '"'), [""]);
    }

    fn t(s: &str) -> Value {
        Value::Text(s.into())
    }

    fn dec7() -> DataType {
        DataType::Decimal {
            precision: 7,
            scale: 2,
        }
    }

    #[test]
    fn if_null_converts_to_the_column_type() {
        let schema = Schema::new(vec![
            Field::new("数量", DataType::Integer),
            Field::new("備考", DataType::String),
        ]);
        let mut f = IfNull::new(vec![("数量".into(), "0".into())], Some("なし".into()));
        f.output_schema(&schema).unwrap();
        let row = Row {
            row: 1,
            values: vec![Value::Null, t("")],
        };
        assert_eq!(
            f.apply(row).unwrap(),
            Outcome::Keep(Row {
                row: 1,
                values: vec![Value::Int(0), t("なし")],
            })
        );
        let mut bad = IfNull::new(vec![("数量".into(), "なし".into())], None);
        let e = bad.output_schema(&schema).unwrap_err().to_string();
        assert!(
            e.contains(
                "column `数量` is integer: the value for NULL `なし` is not a valid integer"
            ),
            "{e}"
        );
    }

    #[test]
    fn map_values() {
        let schema = Schema::new(vec![Field::new("区分", DataType::String)]);
        let rows = |m: &mut MapValues| -> Vec<Vec<Value>> {
            m.output_schema(&schema).unwrap();
            [t("A"), t("C"), Value::Null]
                .into_iter()
                .map(|v| {
                    match m
                        .apply(Row {
                            row: 1,
                            values: vec![v],
                        })
                        .unwrap()
                    {
                        Outcome::Keep(r) => r.values,
                        o => panic!("{o:?}"),
                    }
                })
                .collect()
        };
        let table = vec![
            ("A".to_string(), "法人".to_string()),
            ("".into(), "不明".into()),
        ];
        let mut m = MapValues::new("区分".into(), None, table.clone(), None);
        assert_eq!(
            rows(&mut m),
            [vec![t("法人")], vec![t("C")], vec![t("不明")]]
        );
        let mut m = MapValues::new(
            "区分".into(),
            Some("名".into()),
            table,
            Some("その他".into()),
        );
        assert_eq!(
            rows(&mut m),
            [
                vec![t("A"), t("法人")],
                vec![t("C"), t("その他")],
                vec![Value::Null, t("不明")]
            ]
        );
    }

    #[test]
    fn casts() {
        let dec = DataType::Decimal {
            precision: 5,
            scale: 2,
        };
        assert_eq!(cast(&t("123.45"), dec), Ok(Value::Decimal("123.45".into())));
        assert!(
            cast(&t("123.456"), dec)
                .unwrap_err()
                .contains("no rounding")
        );
        assert!(cast(&t("1234.5"), dec).unwrap_err().contains("too large"));
        assert_eq!(cast(&t(" 42 "), DataType::Integer), Ok(Value::Int(42)));
        assert_eq!(cast(&t("▲1,234"), DataType::Integer), Ok(Value::Int(-1234)));
        assert_eq!(
            cast(&t("(1,234.50)"), dec7()),
            Ok(Value::Decimal("-1234.50".into()))
        );
        assert!(cast(&t("007"), DataType::Integer).is_err());
        assert!(cast(&t("１２"), DataType::Integer).is_err());
        assert_eq!(cast(&t("0"), DataType::Boolean), Ok(Value::Bool(false)));
        assert_eq!(
            cast(&t("R8.11.4"), DataType::Date),
            Ok(Value::Date(
                hoppin_core::date::Date::new(2026, 11, 4).unwrap()
            ))
        );
        assert_eq!(
            cast(&t("2026/11/04"), DataType::Timestamp)
                .unwrap()
                .to_string(),
            "2026-11-04 00:00:00"
        );
        assert_eq!(cast(&Value::Null, DataType::Integer), Ok(Value::Null));
        assert_eq!(cast(&Value::Int(7), DataType::String), Ok(t("7")));
    }

    #[test]
    fn rename_and_normalize() {
        let schema = Schema::new(vec![Field::new("ｺｰﾄﾞ", DataType::String)]);
        let mut r = Rename::new([("ｺｰﾄﾞ", "コード")]);
        assert_eq!(r.output_schema(&schema).unwrap().fields[0].name, "コード");
        let mut n = NormalizeWidth::all();
        n.output_schema(&schema).unwrap();
        let out = n
            .apply(Row {
                row: 1,
                values: vec![t("Ａ－００１ｶﾞ")],
            })
            .unwrap();
        assert_eq!(
            out,
            Outcome::Keep(Row {
                row: 1,
                values: vec![t("A-001ガ")]
            })
        );
    }

    #[test]
    fn clone_rows_handles_counts_and_invalid_input() {
        let schema = Schema::new(vec![Field::new("count", DataType::Integer)]);
        let mut step = CloneRows::new(
            0,
            Some("count".into()),
            Some("copy".into()),
            Some("index".into()),
        );
        let out = step.output_schema(&schema).unwrap();
        assert_eq!(out.names().collect::<Vec<_>>(), ["count", "copy", "index"]);
        let row = |value| Row {
            row: 1,
            values: vec![value],
        };
        for (value, expected) in [
            (Value::Int(2), 3),
            (Value::Int(0), 1),
            (Value::Int(-2), 1),
            (Value::Float(1.5), 3),
            (Value::Decimal("2.9".into()), 3),
            (Value::Bool(true), 2),
        ] {
            let Outcome::Clones {
                row,
                count,
                flag,
                number,
            } = step.apply(row(value)).unwrap()
            else {
                panic!("expected rows")
            };
            let rows: Vec<Row> = clone_rows(row, count, flag, number).collect();
            assert_eq!(rows.len(), expected);
            assert_eq!(&rows[0].values[1..], &[Value::Bool(false), Value::Int(0)]);
            if expected > 1 {
                assert_eq!(&rows[1].values[1..], &[Value::Bool(true), Value::Int(1)]);
            }
        }
        assert!(matches!(
            step.apply(row(Value::Null)).unwrap(),
            Outcome::Reject { .. }
        ));
        assert!(matches!(
            step.apply(row(Value::Text("bad".into()))).unwrap(),
            Outcome::Reject { .. }
        ));
        let mut large = CloneRows::new(
            1_000_000_000,
            None,
            Some("copy".into()),
            Some("index".into()),
        );
        large.output_schema(&schema).unwrap();
        let Outcome::Clones {
            row,
            count,
            flag,
            number,
        } = large.apply(row(Value::Int(1))).unwrap()
        else {
            panic!("expected lazy clones");
        };
        let first: Vec<Row> = clone_rows(row, count, flag, number).take(3).collect();
        assert_eq!(first.len(), 3);
        assert_eq!(first[2].values[2], Value::Int(2));
        let mut duplicate = CloneRows::new(1, None, Some("count".into()), None);
        assert!(duplicate.output_schema(&schema).is_err());
    }

    #[test]
    fn duplicate_constant_column() {
        let schema = Schema::new(vec![Field::new("年月", DataType::String)]);
        assert!(
            AddConstant::new("年月", t("202611"))
                .output_schema(&schema)
                .is_err()
        );
    }

    #[test]
    fn switch_routes() {
        let schema = Schema::new(vec![
            Field::new("n", DataType::Integer),
            Field::new("s", DataType::String),
        ]);
        let row = |n: Value, s: &str| Row {
            row: 1,
            values: vec![n, t(s)],
        };
        let mut sw = Switch::new(
            "n".into(),
            vec![("1".into(), "one".into()), ("".into(), "none".into())],
            false,
            false,
        );
        sw.output_schema(&schema).unwrap();
        assert_eq!(sw.route(&row(Value::Int(1), "")), Some("one"));
        assert_eq!(sw.route(&row(Value::Null, "")), Some("none"));
        assert!(matches!(
            sw.apply(row(Value::Int(2), "")).unwrap(),
            Outcome::Skip
        ));
        let mut sw = Switch::new(
            "s".into(),
            vec![("返".into(), "back".into()), ("品".into(), "goods".into())],
            true,
            true,
        );
        sw.output_schema(&schema).unwrap();
        assert_eq!(sw.route(&row(Value::Null, "返品")), Some("back"));
        assert_eq!(sw.route(&row(Value::Null, "商品")), Some("goods"));
        assert_eq!(sw.route(&row(Value::Null, "通常")), None);
        assert!(matches!(
            sw.apply(row(Value::Null, "通常")).unwrap(),
            Outcome::Keep(_)
        ));
        let mut bad = Switch::new("n".into(), vec![("x".into(), "a".into())], false, false);
        assert!(
            bad.output_schema(&schema)
                .unwrap_err()
                .message
                .contains("case value")
        );
    }

    #[test]
    fn sequences() {
        let schema = Schema::new(vec![Field::new("g", DataType::String)]);
        let run = |mut s: Sequence, gs: &[&str]| -> Vec<i64> {
            s.output_schema(&schema).unwrap();
            gs.iter()
                .map(|g| {
                    match s
                        .apply(Row {
                            row: 1,
                            values: vec![t(g)],
                        })
                        .unwrap()
                    {
                        Outcome::Keep(r) => match r.values[1] {
                            Value::Int(i) => i,
                            _ => panic!(),
                        },
                        _ => panic!(),
                    }
                })
                .collect()
        };
        let g = ["a", "a", "b", "b", "a"];
        assert_eq!(
            run(Sequence::new("n".into(), 1, 1, None, vec![]), &g),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(
            run(Sequence::new("n".into(), 10, 5, Some(20), vec![]), &g),
            [10, 15, 20, 10, 15]
        );
        assert_eq!(
            run(Sequence::new("n".into(), 1, 1, None, vec!["g".into()]), &g),
            [1, 2, 1, 2, 1]
        );
        let mut dup = Sequence::new("g".into(), 1, 1, None, vec![]);
        assert!(dup.output_schema(&schema).is_err());
    }

    #[test]
    fn split_kept_columns_can_append_without_changing_default_order() {
        let input = Schema::new(vec![
            Field::new("source", DataType::String),
            Field::new("tail", DataType::String),
        ]);
        for (append, expected_names, expected_values) in [
            (
                false,
                vec!["source", "first", "second", "tail"],
                vec!["a,b", "a", "b", "z"],
            ),
            (
                true,
                vec!["source", "tail", "first", "second"],
                vec!["a,b", "z", "a", "b"],
            ),
        ] {
            let mut split = Split::new(
                "source".into(),
                Separator::Text(",".into()),
                vec!["first".into(), "second".into()],
                true,
            )
            .append_kept(append);
            assert_eq!(
                split
                    .output_schema(&input)
                    .unwrap()
                    .names()
                    .collect::<Vec<_>>(),
                expected_names
            );
            let Outcome::Keep(row) = split
                .apply(Row {
                    row: 1,
                    values: vec![t("a,b"), t("z")],
                })
                .unwrap()
            else {
                panic!()
            };
            assert_eq!(
                row.values,
                expected_values.into_iter().map(t).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn splits() {
        let schema = Schema::new(vec![
            Field::new("a", DataType::String),
            Field::new("b", DataType::String),
        ]);
        let row = |a: &str| Row {
            row: 1,
            values: vec![t(a), t("x")],
        };
        let mut sp = Split::new(
            "a".into(),
            Separator::Text(" ".into()),
            vec!["p".into(), "q".into()],
            false,
        );
        let out = sp.output_schema(&schema).unwrap();
        assert_eq!(
            out.fields
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["p", "q", "b"]
        );
        match sp.apply(row("東京都 千代田区 丸の内")).unwrap() {
            Outcome::Keep(r) => assert_eq!(r.values, [t("東京都"), t("千代田区"), t("x")]),
            _ => panic!(),
        }
        match sp.apply(row("大阪府")).unwrap() {
            Outcome::Keep(r) => assert_eq!(r.values, [t("大阪府"), Value::Null, t("x")]),
            _ => panic!(),
        }
        let mut sr = SplitRows::new(
            "a".into(),
            Separator::Pattern(regex::Regex::new("[;、]").unwrap()),
            Some("part".into()),
            Some("no".into()),
        );
        sr.output_schema(&schema).unwrap();
        match sr.apply(row("A;B、C")).unwrap() {
            Outcome::Many(rows) => {
                assert_eq!(rows.len(), 3);
                assert_eq!(rows[2].values, [t("A;B、C"), t("x"), t("C"), Value::Int(3)]);
            }
            _ => panic!(),
        }
        let mut sr = SplitRows::new("a".into(), Separator::Text(",".into()), None, None);
        sr.output_schema(&schema).unwrap();
        match sr
            .apply(Row {
                row: 1,
                values: vec![Value::Null, t("x")],
            })
            .unwrap()
        {
            Outcome::Many(rows) => assert_eq!(rows.len(), 1),
            _ => panic!(),
        }
    }
}

#[cfg(test)]
mod delay_tests {
    use super::*;
    #[test]
    fn dynamic_delay_uses_row_fields_and_validates_values() {
        let mut delay = DynamicDelay::new(1, 1000, Some("amount".into()), Some("scale".into()));
        let schema = Schema::new(vec![
            Field::new("amount", DataType::String),
            Field::new("scale", DataType::String),
        ]);
        assert_eq!(delay.output_schema(&schema).unwrap(), schema);
        let row = |amount, scale| Row {
            row: 1,
            values: vec![amount, scale],
        };
        for (amount, scale) in [
            (Value::Null, Value::Null),
            (Value::Text("0".into()), Value::Text("ms".into())),
            (Value::Text("0.4".into()), Value::Text("secs".into())),
            (Value::Text("NaN".into()), Value::Text("ms".into())),
        ] {
            assert!(matches!(
                delay.apply(row(amount, scale)).unwrap(),
                Outcome::Keep(_)
            ));
        }
        assert!(
            delay
                .apply(row(Value::Text("-2".into()), Value::Text("ms".into())))
                .is_err()
        );
        assert!(
            delay
                .apply(row(Value::Text("bad".into()), Value::Text("ms".into())))
                .is_err()
        );
        assert!(
            delay
                .apply(row(Value::Text("0".into()), Value::Text("bad".into())))
                .is_err()
        );
        assert!(
            delay
                .apply(row(
                    Value::Text("999999999999999999999".into()),
                    Value::Text("h".into())
                ))
                .is_err()
        );
        let mut missing = DynamicDelay::new(0, 1, Some("missing".into()), None);
        assert!(missing.output_schema(&schema).is_err());
    }

    #[test]
    fn delay_waits_for_each_row_and_preserves_it() {
        let mut delay = Delay::new(15);
        let schema = Schema::new(vec![]);
        assert_eq!(delay.output_schema(&schema).unwrap(), schema);
        let row = Row {
            row: 4,
            values: vec![],
        };
        let started = std::time::Instant::now();
        for _ in 0..2 {
            match delay.apply(row.clone()).unwrap() {
                Outcome::Keep(actual) => assert_eq!(actual, row),
                _ => panic!("delay did not forward the row"),
            }
        }
        assert!(started.elapsed() >= std::time::Duration::from_millis(30));
    }
}
