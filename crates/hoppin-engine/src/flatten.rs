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
#[path = "../tests/unit/flatten_tests.rs"]
mod tests;
