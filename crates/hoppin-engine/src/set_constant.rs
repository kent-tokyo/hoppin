//! Set an existing field from a textual constant without changing its schema.
use crate::transform::{Outcome, Transform, cast};
use hoppin_core::data::{DataError, DataType, Location, Row, Schema, Value};

pub struct SetConstant {
    column: String,
    text: Option<String>,
    index: usize,
    value: Value,
}
impl SetConstant {
    pub fn new(column: String, text: Option<String>) -> Self {
        Self {
            column,
            text,
            index: 0,
            value: Value::Null,
        }
    }
}
impl Transform for SetConstant {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let ty = input.fields[self.index].ty;
        self.value = match &self.text {
            None => Value::Null,
            Some(text) if text.is_empty() && ty != DataType::String => Value::Null,
            Some(text) => cast(&Value::Text(text.clone()), ty).map_err(|e| {
                DataError::new(
                    Location::default(),
                    format!("column `{}`: {e}", self.column),
                )
            })?,
        };
        Ok(input.clone())
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        row.values[self.index] = self.value.clone();
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
#[path = "../tests/unit/set_constant_tests.rs"]
mod tests;
