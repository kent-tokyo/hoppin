//! Row transforms.

use crate::missing_column as missing;
use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use hoppin_core::date::{parse_date, parse_timestamp};
use hoppin_encoding::normalize::normalize_width;

mod columns;
mod delay;
mod filters;
mod rows;
mod values;
pub use delay::{Delay, DynamicDelay};
#[cfg(test)]
use rows::split_enclosed;

pub use columns::{AddConstant, CsvFields, Remove, Rename, Select};
pub use filters::{Filter, Switch, Where};
pub use rows::{CloneRows, DetectLastRow, FileExists, Separator, Sequence, Split, SplitRows};
use values::PipeNull;
pub use values::{Calc, Cast, IfNull, MapValues, NormalizeWidth, cast, parse_scientific};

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

    /// Propagate reference provenance to nested pipeline executors.
    fn set_reference_trace(&mut self, _trace: std::sync::Arc<crate::reference::ReferenceTrace>) {}
    /// The authenticated caller's content-bound quality exception decisions.
    fn set_quality_review(
        &mut self,
        _step: &str,
        _review: std::sync::Arc<crate::reliability::QualityReview>,
    ) {
    }

    /// Called once after the last row: the rows held back
    /// ([`Outcome::Hold`]), in order.
    /// How the step will do its work, for `run --check`, when there is more
    /// than one way. Known after [`Transform::output_schema`].
    fn explain(&self) -> Option<String> {
        None
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        Ok(Box::new(std::iter::empty()))
    }

    /// The names of the steps whose rows arrive (the main input's, then the
    /// second input's), given before [`Transform::output_schema`].
    fn input_names(&mut self, _main: &[&str], _second: Option<&str>) {}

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

impl<F: FnMut(&Row) -> bool> Filter<F> {
    pub fn new(predicate: F) -> Filter<F> {
        Filter { predicate }
    }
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

#[cfg(test)]
#[path = "../tests/unit/transform_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/transform_delay_tests.rs"]
mod delay_tests;
