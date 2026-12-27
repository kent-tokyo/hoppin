//! Replace nulls according to the input column's data type.
use crate::transform::{Outcome, Transform, cast};
use hoppin_core::data::{DataError, DataType, Row, Schema, Value};

pub struct IfNullType {
    values: Vec<(String, String)>,
    targets: Vec<(usize, String, DataType, String)>,
}

fn kind(ty: DataType) -> &'static str {
    match ty {
        DataType::String => "String",
        DataType::Integer => "Integer",
        DataType::Float => "Number",
        DataType::Decimal { .. } => "BigNumber",
        DataType::Boolean => "Boolean",
        DataType::Date => "Date",
        DataType::Timestamp => "Timestamp",
    }
}

impl IfNullType {
    pub fn new(values: Vec<(String, String)>) -> Self {
        Self {
            values,
            targets: Vec::new(),
        }
    }
}

impl Transform for IfNullType {
    fn output_schema(&mut self, input: &Schema) -> Result<Schema, DataError> {
        self.targets.clear();
        for (i, field) in input.fields.iter().enumerate() {
            if let Some((_, value)) = self
                .values
                .iter()
                .rev()
                .find(|(name, _)| name == kind(field.ty))
                // Hop's Date keeps a time of day, which Hoppin calls a
                // timestamp.
                .or_else(|| {
                    self.values
                        .iter()
                        .rev()
                        .find(|(name, _)| field.ty == DataType::Timestamp && name == "Date")
                })
            {
                self.targets
                    .push((i, value.clone(), field.ty, field.name.clone()));
            }
        }
        Ok(input.clone())
    }
    fn apply(&mut self, mut row: Row) -> Result<Outcome, DataError> {
        for (i, value, ty, name) in &self.targets {
            let null = row.values[*i].is_null()
                || (*ty == DataType::String
                    && matches!(&row.values[*i], Value::Text(s) if s.is_empty()));
            if !null {
                continue;
            }
            let text = Value::Text(value.clone());
            let replacement = cast(&text, *ty).or_else(|reason| match ty {
                // A date alone is that day's midnight.
                DataType::Timestamp => cast(&text, DataType::Date)
                    .and_then(|d| cast(&d, DataType::Timestamp))
                    .map_err(|_| reason),
                _ => Err(reason),
            });
            match replacement {
                Ok(v) => row.values[*i] = v,
                Err(reason) => {
                    return Ok(Outcome::Reject {
                        row,
                        column: Some(name.clone()),
                        reason: format!("column `{name}`: invalid value for null: {reason}"),
                    });
                }
            }
        }
        Ok(Outcome::Keep(row))
    }
}

#[cfg(test)]
#[path = "../tests/unit/if_null_type_tests.rs"]
mod tests;
