//! Steps with two inputs: `join` (inner, left, right and full joins on
//! key columns), `lookup` (add columns from a lookup table) and `append`
//! (one input after the other).
//!
//! Both take the rows of their two inputs in whatever order they arrive and
//! never wait for one input while the other is blocked, so a pipeline where
//! both inputs come from the same step cannot deadlock. What they hold back
//! is kept within a memory budget and spills to temporary files beyond it.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

use hoppin_core::data::{DataError, DataType, Field, Location, Row, Schema, Value};

use crate::blocking::{Sort, SortKey, key_text};
use crate::spill::{DEFAULT_MEMORY, Run, cmp_values, row_size};
use crate::transform::{Outcome, Rows, Transform, cast};
use hoppin_core::limits::step_memory;

mod append;
mod diff;
mod lookup;
pub const LOOKUP_OPTION_KEYS: &[&str] = &[
    "mode",
    "reference-memory",
    "nulls-equal",
    "unmatched",
    "match-status",
    "match-count",
    "matched-key",
    "match-score",
    "priority",
    "priority-desc",
    "as-of",
    "valid-from",
    "valid-to",
    "allow-overlaps",
    "version-column",
    "reference-version",
    "fuzzy-threshold",
    "block-by",
    "fuzzy-normalize",
];
mod lookup_options;
pub use lookup_options::{LookupOptions, MatchMode, Unmatched};
mod merge;
pub use append::Append;
pub(crate) use append::replay;
pub use diff::Diff;
pub use lookup::Lookup;
use merge::{Groups, cmp_keys};
pub use merge::{Join, JoinType};

fn missing(name: &str, schema: &Schema, side: &str) -> DataError {
    let msg = crate::suggest::unknown_column(name, schema);
    DataError::new(Location::default(), format!("{side}: {msg}"))
}

fn index(names: &[String], schema: &Schema, side: &str) -> Result<Vec<usize>, DataError> {
    names
        .iter()
        .map(|n| schema.index_of(n).ok_or_else(|| missing(n, schema, side)))
        .collect()
}

/// Key columns of both sides must have the same type, or no row would match.
fn same_types(
    a: &Schema,
    ai: &[usize],
    b: &Schema,
    bi: &[usize],
    names: (&str, &str),
) -> Result<(), DataError> {
    for (&i, &j) in ai.iter().zip(bi) {
        let (fa, fb) = (&a.fields[i], &b.fields[j]);
        let num = |t: DataType| {
            matches!(
                t,
                DataType::Integer | DataType::Decimal { .. } | DataType::Float
            )
        };
        if fa.ty != fb.ty && !(num(fa.ty) && num(fb.ty)) {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "key `{}` ({}) is {} but `{}` ({}) is {}, so no row would match; add a cast step so that both are the same type, for example columns = {{ \"{}\" = \"{}\" }}",
                    fa.name, names.0, fa.ty, fb.name, names.1, fb.ty, fb.name, fa.ty
                ),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/join_tests.rs"]
mod tests;
