//! Steps that see all rows before they yield any (sort, group by) and
//! duplicate removal. Sorts and aggregates that outgrow their memory write
//! sorted runs to temporary files and merge them at the end.

mod aggregate;
mod group_by;
mod sort;
mod unique;
use crate::missing_column as missing;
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
use hoppin_core::limits::step_memory;
use rust_decimal::Decimal;

use crate::expr::{
    Arith, DIV_SCALE, Expr, Num, dec_value, divide, exact, exact_add, has_the_places, num, numeric,
    operand,
};
use crate::held::Held;
use crate::spill::{
    Key, Merge, Run, cmp_rows, cmp_values, compact, row_size, sort_rows, value_size,
};
use crate::transform::{Outcome, Rows, Transform};
use crate::wide::Wide;

#[cfg(test)]
#[path = "../tests/unit/blocking_tests.rs"]
mod tests;
