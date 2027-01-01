//! `range` of `parquet-input`: keep the rows whose integer or date column is
//! in `[from, to)`, and skip the row groups whose statistics show they hold
//! none. NULL is never in a range.

use arrow_array::cast::AsArray;
use arrow_array::types::{Date32Type, Int32Type, Int64Type};
use arrow_array::{Array, RecordBatch};
use arrow_schema::{DataType as A, Schema as ASchema};
use chrono::NaiveDate;
use parquet::file::metadata::ParquetMetaData;
use parquet::file::statistics::Statistics;
use serde::Deserialize;

/// A half-open range on one column.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParquetRange {
    pub column: String,
    /// Inclusive; `YYYY-MM-DD` or an integer.
    #[serde(default)]
    pub from: Option<String>,
    /// Exclusive.
    #[serde(default)]
    pub to: Option<String>,
}

/// A range checked against the file's column.
pub(super) struct Bounds {
    /// Root column index in the file.
    pub root: usize,
    column: String,
    from: i64,
    /// Exclusive.
    to: i64,
}

impl Bounds {
    pub(super) fn new(range: &ParquetRange, schema: &ASchema) -> Result<Bounds, String> {
        let name = &range.column;
        let Some(root) = schema.fields().iter().position(|f| f.name() == name) else {
            return Err(format!("range column `{name}` is not in the file"));
        };
        let date = match schema.field(root).data_type() {
            A::Int32 | A::Int64 => false,
            A::Date32 => true,
            other => {
                return Err(format!(
                    "range works on integer and date columns; `{name}` is {other}"
                ));
            }
        };
        let parse = |v: &Option<String>, open: i64| -> Result<i64, String> {
            let Some(v) = v else { return Ok(open) };
            if date {
                let d = NaiveDate::parse_from_str(v, "%Y-%m-%d")
                    .map_err(|_| format!("range on `{name}`: `{v}` is not a YYYY-MM-DD date"))?;
                Ok((d - NaiveDate::default()).num_days())
            } else {
                v.parse()
                    .map_err(|_| format!("range on `{name}`: `{v}` is not an integer"))
            }
        };
        if range.from.is_none() && range.to.is_none() {
            return Err("range needs `from`, `to` or both".into());
        }
        Ok(Bounds {
            root,
            column: name.clone(),
            from: parse(&range.from, i64::MIN)?,
            to: parse(&range.to, i64::MAX)?,
        })
    }

    /// The row groups that may hold rows in the range, each with the
    /// 1-based number of its first row and its length.
    pub(super) fn groups(&self, meta: &ParquetMetaData) -> (Vec<usize>, Vec<(u64, u64)>) {
        let (mut keep, mut spans, mut first) = (Vec::new(), Vec::new(), 1u64);
        for (i, group) in meta.row_groups().iter().enumerate() {
            let rows = u64::try_from(group.num_rows()).unwrap_or(0);
            let stats = group
                .columns()
                .iter()
                .find(|c| c.column_path().parts() == [self.column.clone()])
                .and_then(|c| c.statistics());
            let (min, max) = match stats {
                Some(Statistics::Int32(s)) => (
                    s.min_opt().map(|&v| i64::from(v)),
                    s.max_opt().map(|&v| i64::from(v)),
                ),
                Some(Statistics::Int64(s)) => (s.min_opt().copied(), s.max_opt().copied()),
                _ => (None, None),
            };
            // Without statistics the group is read.
            let none = max.is_some_and(|m| m < self.from) || min.is_some_and(|m| m >= self.to);
            if !none {
                keep.push(i);
                spans.push((first, rows));
            }
            first += rows;
        }
        (keep, spans)
    }

    /// Whether row `i` of the batch is in the range.
    pub(super) fn has(&self, batch: &RecordBatch, at: usize, i: usize) -> bool {
        let col = batch.column(at);
        if col.is_null(i) {
            return false;
        }
        let v = match col.data_type() {
            A::Int32 => i64::from(col.as_primitive::<Int32Type>().value(i)),
            A::Int64 => col.as_primitive::<Int64Type>().value(i),
            A::Date32 => i64::from(col.as_primitive::<Date32Type>().value(i)),
            _ => return false,
        };
        v >= self.from && v < self.to
    }
}
