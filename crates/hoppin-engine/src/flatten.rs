//! Turn consecutive rows into columns, using the last row as the base.
use crate::transform::{Outcome, Rows, Transform};
use hoppin_core::data::{DataError, Field, Location, Row, Schema, Value};

pub struct Flatten {
    column: String,
    targets: Vec<String>,
    index: usize,
    values: Vec<Value>,
    previous: Option<Row>,
}

impl Flatten {
    pub fn new(column: String, targets: Vec<String>) -> Self {
        Self {
            column,
            targets,
            index: 0,
            values: Vec::new(),
            previous: None,
        }
    }
    fn output(&mut self, mut row: Row) -> Row {
        row.values.remove(self.index);
        row.values.append(&mut self.values);
        row
    }
}

impl Transform for Flatten {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        if self.targets.is_empty() {
            return Err(DataError::new(
                Location::default(),
                "flatten requires at least one target column",
            ));
        }
        self.index = input.index_of(&self.column).ok_or_else(|| {
            DataError::new(
                Location::default(),
                crate::suggest::unknown_column(&self.column, input),
            )
        })?;
        let original = &input.fields[self.index];
        let mut fields = input.fields.clone();
        fields.remove(self.index);
        for target in &self.targets {
            if target.is_empty() || fields.iter().any(|f| f.name == *target) {
                return Err(DataError::new(
                    Location::default(),
                    format!("flatten target `{target}` is empty or already exists"),
                ));
            }
            let mut field: Field = original.clone();
            field.name = target.clone();
            field.nullable = true;
            fields.push(field);
        }
        Ok(Schema::new(fields))
    }
    fn apply(&mut self, row: Row) -> Result<Outcome, DataError> {
        self.values.push(row.values[self.index].clone());
        if self.values.len() == self.targets.len() {
            let out = self.output(row);
            self.previous = None;
            Ok(Outcome::Keep(out))
        } else {
            self.previous = Some(row);
            Ok(Outcome::Hold)
        }
    }
    fn finish(&mut self) -> Result<Rows<'_>, DataError> {
        let output = self.previous.take().map(|mut row| {
            row.values.remove(self.index);
            let base_len = row.values.len();
            row.values.append(&mut self.values);
            row.values
                .resize(base_len + self.targets.len(), Value::Null);
            row
        });
        Ok(Box::new(output.into_iter().map(Ok)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hoppin_core::data::DataType;
    fn make() -> Flatten {
        Flatten::new("value".into(), vec!["first".into(), "second".into()])
    }
    fn schema() -> Schema {
        Schema::new(vec![
            Field::new("id", DataType::Integer),
            Field::new("value", DataType::String),
            Field::new("tail", DataType::String),
        ])
    }
    fn row(id: i64, value: Value) -> Row {
        Row {
            row: id as u64,
            values: vec![Value::Int(id), value, Value::Text(format!("t{id}"))],
        }
    }
    #[test]
    fn flatten_full_and_partial_groups_uses_last_row() {
        let mut f = make();
        let schema = f.output_schema(&schema()).unwrap();
        assert_eq!(
            schema.names().collect::<Vec<_>>(),
            ["id", "tail", "first", "second"]
        );
        assert!(matches!(
            f.apply(row(1, Value::Text("a".into()))).unwrap(),
            Outcome::Hold
        ));
        let Outcome::Keep(full) = f.apply(row(2, Value::Text("b".into()))).unwrap() else {
            panic!()
        };
        assert_eq!(
            full.values,
            [
                Value::Int(2),
                Value::Text("t2".into()),
                Value::Text("a".into()),
                Value::Text("b".into())
            ]
        );
        assert!(matches!(
            f.apply(row(3, Value::Null)).unwrap(),
            Outcome::Hold
        ));
        let partial = f.finish().unwrap().next().unwrap().unwrap();
        assert_eq!(
            partial.values,
            [
                Value::Int(3),
                Value::Text("t3".into()),
                Value::Null,
                Value::Null
            ]
        );
    }
    #[test]
    fn empty_input_and_invalid_schema() {
        let mut f = make();
        f.output_schema(&schema()).unwrap();
        assert_eq!(f.finish().unwrap().count(), 0);
        assert!(
            Flatten::new("missing".into(), vec!["x".into()])
                .output_schema(&schema())
                .is_err()
        );
        assert!(
            Flatten::new("value".into(), vec![])
                .output_schema(&schema())
                .is_err()
        );
        assert!(
            Flatten::new("value".into(), vec!["id".into()])
                .output_schema(&schema())
                .is_err()
        );
        assert!(
            Flatten::new("value".into(), vec!["x".into(), "x".into()])
                .output_schema(&schema())
                .is_err()
        );
    }
}
