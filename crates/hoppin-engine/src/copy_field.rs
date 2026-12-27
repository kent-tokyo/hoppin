//! Copy a field to another existing field without changing the schema.
use crate::transform::{Outcome, Transform};
use hoppin_core::data::{DataError, DataType, Location, Row, Schema};

pub struct CopyField {
    from: String,
    to: String,
    source: usize,
    target: usize,
}

impl CopyField {
    pub fn new(from: String, to: String) -> Self {
        Self {
            from,
            to,
            source: 0,
            target: 0,
        }
    }
}

impl Transform for CopyField {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        let missing = |name: &str| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(name, input),
            )
        };
        self.source = input
            .index_of(&self.from)
            .ok_or_else(|| missing(&self.from))?;
        self.target = input.index_of(&self.to).ok_or_else(|| missing(&self.to))?;
        let source = input.fields[self.source].ty;
        let target = input.fields[self.target].ty;
        let same_type = source == target
            || matches!(
                (source, target),
                (DataType::Decimal { .. }, DataType::Decimal { .. })
            );
        if !same_type {
            return Err(DataError::new(
                Location::default(),
                format!(
                    "cannot copy `{}` ({source}) to `{}` ({target}): field types must match",
                    self.from, self.to
                ),
            ));
        }
        Ok(input.clone())
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        row.values[self.target] = row.values[self.source].clone();
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
#[path = "../tests/unit/copy_field_tests.rs"]
mod tests;
