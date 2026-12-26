//! Steps that see all rows before they yield any (sort, group by) and
//! duplicate removal. Sorts and aggregates that outgrow their memory write
//! sorted runs to temporary files and merge them at the end.

mod aggregate;
mod group_by;
mod sort;
mod unique;
use aggregate::State;
#[cfg(test)]
use aggregate::Variance;
pub use aggregate::{AggFn, Aggregate};
pub use group_by::GroupBy;
use sort::key_text_into;
pub use sort::{Sort, SortKey, key_text, sort_key};
pub use unique::{Unique, UniqueConsecutive};

#[cfg(test)]
#[path = "../tests/unit/group_ignore_tests.rs"]
mod group_ignore_tests;

mod group_by_all;
pub use group_by_all::GroupByAll;

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};
use rust_decimal::Decimal;

use crate::expr::{DIV_SCALE, Expr, Num, dec_value, divide, exact_add, num, numeric};
use crate::spill::{
    DEFAULT_MEMORY, Key, Merge, Run, cmp_rows, cmp_values, compact, row_size, sort_rows, value_size,
};
use crate::transform::{Outcome, Rows, Transform};

fn missing(name: &str, schema: &Schema) -> DataError {
    DataError::new(
        Location::default(),
        crate::suggest::unknown_column(name, schema),
    )
}

#[cfg(test)]
#[path = "../tests/unit/blocking_tests.rs"]
mod tests;
