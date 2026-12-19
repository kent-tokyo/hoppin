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
mod tests {
    use super::*;
    use hoppin_core::data::{Field, Value};

    #[test]
    fn preserves_schema_and_nulls_and_rejects_mismatches() {
        let schema = Schema::new(vec![
            Field::new("source", DataType::String),
            Field::new("target", DataType::String),
            Field::new("amount", DataType::Integer),
        ]);
        let mut copy = CopyField::new("source".into(), "target".into());
        assert_eq!(copy.output_schema(&schema).unwrap(), schema);
        let Outcome::Keep(row) = copy
            .apply(Row {
                row: 3,
                values: vec![Value::Null, Value::Text("old".into()), Value::Int(7)],
            })
            .unwrap()
        else {
            panic!("copy did not keep row")
        };
        assert_eq!(row.values, vec![Value::Null, Value::Null, Value::Int(7)]);
        assert!(
            CopyField::new("source".into(), "amount".into())
                .output_schema(&schema)
                .is_err()
        );
        assert!(
            CopyField::new("missing".into(), "target".into())
                .output_schema(&schema)
                .is_err()
        );
        assert!(
            CopyField::new("source".into(), "missing".into())
                .output_schema(&schema)
                .is_err()
        );
    }
    #[test]
    fn decimal_fields_with_different_metadata_are_same_hop_type() {
        let schema = Schema::new(vec![
            Field::new(
                "source",
                DataType::Decimal {
                    precision: 38,
                    scale: 6,
                },
            ),
            Field::new(
                "target",
                DataType::Decimal {
                    precision: 12,
                    scale: 2,
                },
            ),
        ]);
        let mut copy = CopyField::new("source".into(), "target".into());
        copy.output_schema(&schema).unwrap();
        let Outcome::Keep(row) = copy
            .apply(Row {
                row: 0,
                values: vec![Value::Decimal("123.456".into()), Value::Null],
            })
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(row.values[1], Value::Decimal("123.456".into()));
    }
}
