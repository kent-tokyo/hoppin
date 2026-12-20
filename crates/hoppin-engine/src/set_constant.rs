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
mod tests {
    use super::*;
    use hoppin_core::data::Field;

    #[test]
    fn constants_preserve_schema_and_check_types() {
        let schema = Schema::new(vec![
            Field::new("amount", DataType::Integer),
            Field::new("code", DataType::String),
        ]);
        let mut set = SetConstant::new("amount".into(), Some("123".into()));
        assert_eq!(set.output_schema(&schema).unwrap(), schema);
        let Outcome::Keep(row) = set
            .apply(Row {
                row: 1,
                values: vec![Value::Null, Value::Text("x".into())],
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(row.values, vec![Value::Int(123), Value::Text("x".into())]);
        let mut empty = SetConstant::new("amount".into(), Some(String::new()));
        empty.output_schema(&schema).unwrap();
        let Outcome::Keep(row) = empty
            .apply(Row {
                row: 1,
                values: vec![Value::Int(1), Value::Null],
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(row.values[0], Value::Null);
        assert!(
            SetConstant::new("amount".into(), Some("invalid".into()))
                .output_schema(&schema)
                .is_err()
        );
        assert!(
            SetConstant::new("absent".into(), Some("1".into()))
                .output_schema(&schema)
                .is_err()
        );
        let mut text = SetConstant::new("code".into(), Some(String::new()));
        text.output_schema(&schema).unwrap();
        let Outcome::Keep(row) = text
            .apply(Row {
                row: 1,
                values: vec![Value::Null, Value::Null],
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(row.values[1], Value::Text(String::new()));
    }
}
